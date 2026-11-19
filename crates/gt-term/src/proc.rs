//! Información de procesos en macOS (libproc / sysctl), sin dependencias extra.

use std::ffi::CStr;
use std::os::fd::RawFd;
use std::path::PathBuf;

/// Grupo de procesos en primer plano del PTY (el que recibe el teclado).
pub fn foreground_pgid(master: RawFd) -> Option<i32> {
    let pgid = unsafe { libc::tcgetpgrp(master) };
    (pgid > 0).then_some(pgid)
}

/// Ruta del ejecutable de un proceso.
pub fn exe_path(pid: i32) -> Option<String> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

/// Argumentos (`argv`) de un proceso vía `KERN_PROCARGS2`.
pub fn args(pid: i32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return Vec::new();
        }
    }
    let mut buf = vec![0u8; size];
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return Vec::new();
        }
    }
    buf.truncate(size);
    if buf.len() < 4 {
        return Vec::new();
    }
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).max(0) as usize;
    let mut rest = &buf[4..];
    // Saltar la ruta del ejecutable y el relleno de NULs.
    let Some(end) = rest.iter().position(|&b| b == 0) else {
        return Vec::new();
    };
    rest = &rest[end..];
    let start = rest.iter().position(|&b| b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    rest.split(|&b| b == 0)
        .take(argc)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// Directorio de trabajo actual de un proceso.
pub fn cwd(pid: i32) -> Option<PathBuf> {
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let raw: &[libc::c_char; 1024] =
        unsafe { &*(info.pvi_cdir.vip_path.as_ptr() as *const [libc::c_char; 1024]) };
    let s = unsafe { CStr::from_ptr(raw.as_ptr()) };
    let p = PathBuf::from(s.to_string_lossy().into_owned());
    (!p.as_os_str().is_empty()).then_some(p)
}

/// Nombre base de una ruta (`/usr/bin/node` → `node`).
pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_process_info() {
        let pid = std::process::id() as i32;
        let exe = exe_path(pid).unwrap();
        assert!(!exe.is_empty());
        let a = args(pid);
        assert!(!a.is_empty());
        assert_eq!(cwd(pid).unwrap(), std::env::current_dir().unwrap());
    }
}
