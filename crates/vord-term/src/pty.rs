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
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::Arc;

use alacritty_terminal::event::WindowSize;
use vord_core::PaneId;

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

        let mut cmd = match &opts.command {
            Some(c) => {
                let mut cmd = Command::new(&shell_path);
                cmd.args(["-l", "-i", "-c", c]);
                cmd
            }
            None if opts.shell.as_deref().is_some_and(|s| !s.is_empty()) => {
                let mut cmd = Command::new(&shell_path);
                cmd.arg("-l");
                cmd
            }
            None => default_login_command(&shell_path, &user.user, &user.home),
        };

        cmd.stdin(Stdio::from(slave.try_clone()?));
        cmd.stderr(Stdio::from(slave.try_clone()?));
        cmd.stdout(Stdio::from(slave));

        cmd.env("USER", &user.user);
        cmd.env("HOME", &user.home);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Vord");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        cmd.env("VORD_PANE_ID", pane.0.to_string());
        cmd.env("VORD_SOCKET", opts.socket.display().to_string());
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

fn default_login_command(shell: &str, user: &str, home: &str) -> Command {
    let shell_name = shell.rsplit('/').next().unwrap_or("zsh");
    let hush = Path::new(home).join(".hushlogin").exists();
    let flags = if hush { "-qflp" } else { "-flp" };
    let mut cmd = Command::new("/usr/bin/login");
    cmd.args([
        flags,
        user,
        "/bin/zsh",
        "-fc",
        "exec -a \"$1\" \"$2\"",
        "--",
        &format!("-{shell_name}"),
        shell,
    ]);
    cmd
}
