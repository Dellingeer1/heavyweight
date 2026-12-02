//! PTY nativo para macOS: `openpty` + `Command` + `TIOCSWINSZ`.
//!
//! Reemplaza `alacritty_terminal::tty::Pty` para:
//! - no abrir pipes de `signal-hook` (ahorra 2 fds por pane; el reactor usa kqueue `EVFILT_PROC`);
//! - devolver `io::Result` en `resize` en vez de llamar `process::exit(1)`;
//! - no enviar `SIGHUP` ni hacer `wait()` sobre un PID ya recolectado;
//! - no inyectar variables de entorno de Alacritty/X11 (`ALACRITTY_WINDOW_ID`, `WINDOWID`).

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::Arc;

use alacritty_terminal::event::WindowSize;
use hw_core::PaneId;

use crate::reactor::SpawnOptions;

pub struct Pty {
    child: Child,
    master: Arc<File>,
    reaped: bool,
}

impl Pty {
    pub fn spawn(pane: PaneId, opts: &SpawnOptions) -> io::Result<Self> {
        let mut ws = to_winsize(opts.size);
        let mut master_raw: libc::c_int = -1;
        let mut slave_raw: libc::c_int = -1;
        let rc = unsafe {
            libc::openpty(
                &mut master_raw,
                &mut slave_raw,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut ws,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `openpty` devolvió dos fds abiertos nuevos.
        let master = unsafe { OwnedFd::from_raw_fd(master_raw) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave_raw) };

        set_cloexec(master.as_raw_fd())?;
        set_cloexec(slave.as_raw_fd())?;
        enable_utf8(master.as_raw_fd());
        set_nonblocking(master.as_raw_fd())?;

        let user = ShellUser::from_env()?;
        let shell_path = opts
            .shell
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| user.shell.clone());

        let mut cmd = match (&opts.command, &opts.first_command) {
            (Some(c), _) => {
                let mut cmd = Command::new(&shell_path);
                cmd.args(["-l", "-i", "-c", c]);
                cmd
            }
            (None, Some(c)) => {
                let mut cmd = Command::new(&shell_path);
                let script = first_command_script(c, &shell_path);
                cmd.args(["-l", "-i", "-c", &script]);
                cmd
            }
            (None, None) if opts.shell.as_deref().is_some_and(|s| !s.is_empty()) => {
                let mut cmd = Command::new(&shell_path);
                cmd.arg("-l");
                cmd
            }
            (None, None) => default_login_command(&shell_path, &user.user),
        };

        cmd.stdin(Stdio::from(slave.try_clone()?));
        cmd.stderr(Stdio::from(slave.try_clone()?));
        cmd.stdout(Stdio::from(slave));

        cmd.env("USER", &user.user);
        cmd.env("HOME", &user.home);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Heavyweight");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        // Ambas familias durante la 1.1: los hooks ya instalados llaman al
        // binario de Vord 1.0, que solo lee `VORD_*`, y así reportan igual a
        // esta app (el IPC es el mismo).
        let pane_id = pane.0.to_string();
        let socket = opts.socket.display().to_string();
        for prefix in [hw_core::env::PREFIX, hw_core::env::LEGACY_PREFIX] {
            cmd.env(format!("{prefix}PANE_ID"), &pane_id);
            cmd.env(format!("{prefix}SOCKET"), &socket);
        }
        if std::env::var_os("LANG").is_none() {
            let lang = std::env::var("LC_ALL")
                .or_else(|_| std::env::var("LC_CTYPE"))
                .ok()
                .filter(|v| !v.is_empty() && v.to_ascii_uppercase().contains("UTF-8"))
                .unwrap_or_else(|| "en_US.UTF-8".into());
            cmd.env("LANG", lang);
        }

        let cwd = opts
            .cwd
            .is_dir()
            .then(|| CString::new(opts.cwd.as_os_str().as_bytes()).ok())
            .flatten();

        // SAFETY: solo se invocan syscalls async-signal-safe dentro de `pre_exec`.
        unsafe {
            cmd.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                if let Some(dir) = cwd.as_ref() {
                    let _ = libc::chdir(dir.as_ptr());
                }
                // `Command` ya duplicó `slave` en fd 0 (stdin) antes de `pre_exec`.
                if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                libc::signal(libc::SIGCHLD, libc::SIG_DFL);
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                libc::signal(libc::SIGALRM, libc::SIG_DFL);
                Ok(())
            });
        }

        let child = cmd.spawn().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "no se pudo lanzar '{}': {e}",
                    cmd.get_program().to_string_lossy()
                ),
            )
        })?;

        Ok(Self {
            child,
            master: Arc::new(File::from(master)),
            reaped: false,
        })
    }

    pub fn pid(&self) -> i32 {
        self.child.id() as i32
    }

    pub fn file(&self) -> &File {
        &self.master
    }

    pub fn master_handle(&self) -> Arc<File> {
        self.master.clone()
    }

    /// Actualiza el tamaño del PTY sin abortar el proceso si el fd ya se cerró.
    pub fn resize(&self, size: WindowSize) -> io::Result<()> {
        let ws = to_winsize(size);
        let rc = unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &ws) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Intenta recolectar el proceso hijo sin bloquear.
    /// Devuelve `Ok(Some(code))` si ya terminó (y marca el PTY como recolectado).
    pub fn try_wait(&mut self) -> io::Result<Option<Option<i32>>> {
        if self.reaped {
            return Ok(None);
        }
        match self.child.try_wait()? {
            Some(status) => {
                self.reaped = true;
                Ok(Some(status.code()))
            }
            None => Ok(None),
        }
    }

    /// Cierre rápido al salir de la app: envía SIGHUP sin esperar al hijo.
    pub fn detach_on_shutdown(&mut self) {
        if !self.reaped {
            unsafe { libc::kill(self.child.id() as i32, libc::SIGHUP) };
            self.reaped = true;
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if !self.reaped {
            unsafe { libc::kill(self.child.id() as i32, libc::SIGHUP) };
            let _ = self.child.try_wait();
        }
    }
}

fn to_winsize(size: WindowSize) -> libc::winsize {
    let ws_row = size.num_lines as libc::c_ushort;
    let ws_col = size.num_cols as libc::c_ushort;
    let ws_xpixel = ws_col.saturating_mul(size.cell_width as libc::c_ushort);
    let ws_ypixel = ws_row.saturating_mul(size.cell_height as libc::c_ushort);
    libc::winsize {
        ws_row,
        ws_col,
        ws_xpixel,
        ws_ypixel,
    }
}

fn set_cloexec(fd: libc::c_int) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn set_nonblocking(fd: libc::c_int) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn enable_utf8(fd: libc::c_int) {
    let mut termios = MaybeUninit::<libc::termios>::uninit();
    if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } == 0 {
        let mut termios = unsafe { termios.assume_init() };
        termios.c_iflag |= libc::IUTF8;
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) };
    }
}

struct ShellUser {
    user: String,
    home: String,
    shell: String,
}

impl ShellUser {
    fn from_env() -> io::Result<Self> {
        let mut buf = [0 as libc::c_char; 1024];
        let mut entry = MaybeUninit::<libc::passwd>::uninit();
        let mut res: *mut libc::passwd = ptr::null_mut();
        let uid = unsafe { libc::getuid() };
        let pw = unsafe {
            let status = libc::getpwuid_r(
                uid,
                entry.as_mut_ptr(),
                buf.as_mut_ptr(),
                buf.len(),
                &mut res,
            );
            if status == 0 && !res.is_null() {
                let e = entry.assume_init();
                Some((
                    CStr::from_ptr(e.pw_name).to_string_lossy().into_owned(),
                    CStr::from_ptr(e.pw_dir).to_string_lossy().into_owned(),
                    CStr::from_ptr(e.pw_shell).to_string_lossy().into_owned(),
                ))
            } else {
                None
            }
        };

        let user = std::env::var("USER")
            .ok()
            .or_else(|| pw.as_ref().map(|p| p.0.clone()))
            .ok_or_else(|| io::Error::other("no se pudo determinar USER"))?;
        let home = std::env::var("HOME")
            .ok()
            .or_else(|| pw.as_ref().map(|p| p.1.clone()))
            .ok_or_else(|| io::Error::other("no se pudo determinar HOME"))?;
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| pw.as_ref().map(|p| p.2.clone()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/zsh".into());
        Ok(Self { user, home, shell })
    }
}

/// Script para `-c`: corre `cmd` y al terminar reemplaza el shell por uno de
/// login con el mismo PID. Escapa comillas simples en la ruta del shell.
fn first_command_script(cmd: &str, shell: &str) -> String {
    let quoted = shell.replace('\'', "'\\''");
    format!("{cmd}; exec '{quoted}' -l")
}

/// Programa y `argv[0]` del shell de login por defecto: el propio shell con
/// `argv[0]` = `-<nombre>` (`/bin/zsh` → `-zsh`), la convención con la que un
/// shell se reconoce como de login, igual que cuando lo lanza `login`.
fn login_shell_argv0(shell: &str) -> (&str, String) {
    let name = shell.rsplit('/').next().filter(|n| !n.is_empty());
    (shell, format!("-{}", name.unwrap_or(shell)))
}

/// Shell de login lanzado directo, sin `/usr/bin/login` en medio (ahorra un
/// proceso por pane). Define lo que `login -p` agregaba al entorno: `LOGNAME`,
/// `SHELL` y un `PATH` mínimo si no hay ninguno (`path_helper`, desde
/// `/etc/zprofile`, lo completa). `USER` y `HOME` se definen para todos los
/// casos en `Pty::spawn`.
fn default_login_command(shell: &str, user: &str) -> Command {
    let (program, argv0) = login_shell_argv0(shell);
    let mut cmd = Command::new(program);
    cmd.arg0(argv0);
    cmd.env("LOGNAME", user);
    cmd.env("SHELL", shell);
    if std::env::var_os("PATH").is_none_or(|p| p.is_empty()) {
        cmd.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_shell_uses_dash_basename_as_argv0() {
        assert_eq!(login_shell_argv0("/bin/zsh"), ("/bin/zsh", "-zsh".into()));
        assert_eq!(
            login_shell_argv0("/opt/homebrew/bin/fish"),
            ("/opt/homebrew/bin/fish", "-fish".into())
        );
        assert_eq!(login_shell_argv0("bash"), ("bash", "-bash".into()));
    }

    #[test]
    fn login_shell_command_runs_shell_directly() {
        let cmd = default_login_command("/bin/zsh", "alguien");
        assert_eq!(cmd.get_program(), "/bin/zsh");
        assert_eq!(cmd.get_args().count(), 0);
        let env: Vec<_> = cmd.get_envs().collect();
        assert!(env.contains(&("LOGNAME".as_ref(), Some("alguien".as_ref()))));
        assert!(env.contains(&("SHELL".as_ref(), Some("/bin/zsh".as_ref()))));
    }

    #[test]
    fn login_shell_is_a_login_shell() {
        // `-zsh` como argv[0] hace que zsh se considere de login.
        let out = default_login_command("/bin/zsh", "alguien")
            .args(["-f", "-c", "[[ -o login ]] && print -r -- $0"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "-zsh");
    }

    #[test]
    fn first_command_script_escapa_ruta_del_shell() {
        assert_eq!(
            first_command_script("claude --resume abc", "/bin/zsh"),
            "claude --resume abc; exec '/bin/zsh' -l"
        );
        assert_eq!(
            first_command_script("claude --resume abc", "/opt/mi shell/zsh"),
            "claude --resume abc; exec '/opt/mi shell/zsh' -l"
        );
        assert_eq!(
            first_command_script("claude --resume abc", "/opt/it's a/shell"),
            "claude --resume abc; exec '/opt/it'\\''s a/shell' -l"
        );
    }
}
