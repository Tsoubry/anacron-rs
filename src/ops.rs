use std::{
    fs::{self, File, OpenOptions, Permissions, set_permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        io::OwnedFd,
    },
    path::{Path, PathBuf},
    rc::Rc,
};

use nix::{
    fcntl::{FcntlArg, FdFlag, Flock, FlockArg, fcntl},
    unistd::{fchown, getgid, getuid},
};

use crate::error::{CriticalError, ProcessResult};

fn build_path(spooldir: &str, ident: &str) -> PathBuf {
    Path::new(spooldir).join(ident)
}

pub fn open_timestamp_file(spooldir: &str, ident: Rc<String>) -> ProcessResult<OwnedFd> {
    let path = build_path(spooldir, &ident.clone());

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&path)
        .map_err(|_| CriticalError::TsFileOpenError(ident.clone()))?;

    let fd = OwnedFd::try_from(file).map_err(|_| CriticalError::TsFileOpenError(ident))?;

    // Set close-on-exec flag
    if let Err(e) = fcntl(&fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)) {
        return Err(CriticalError::TsFileCloseOnExecError(path.into_os_string(), e));
    }

    // Change ownership to current user and group
    if fchown(&fd, Some(getuid()), Some(getgid())).is_err() {
        return Err(CriticalError::TsFileChownError(path.into_os_string()));
    }

    // Set file permissions to 0600
    if let Err(e) = set_permissions(&path, Permissions::from_mode(0o600)) {
        return Err(CriticalError::TsFilePermissionsError(path.into_os_string(), e));
    }

    Ok(fd)
}

/// Attempts to put an exclusive `fcntl()` lock on file `fd`.
pub fn lock_file(fd: OwnedFd) -> bool {
    Flock::lock(fd, FlockArg::LockExclusive).is_ok()
}

pub fn update_timestamp_file(
    fd: OwnedFd,
    job_ident: Rc<String>,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    let mut file = File::from(fd);

    // Truncate the file to overwrite existing contents
    file.set_len(0)
        .map_err(|_| CriticalError::TsFileUpdateError(job_ident.clone()))?;

    writeln!(file, "{:04}{:02}{:02}", year, month, day_of_month)
        .map_err(|_| CriticalError::TsFileUpdateError(job_ident))?;

    Ok(())
}

pub fn read_timestamp_file(fd: &OwnedFd) -> io::Result<[u8; 8]> {
    let cloned_fd = fd.try_clone()?;

    let mut file = File::from(cloned_fd);
    let mut buf = [0u8; 8];

    file.read(&mut buf[..])?;

    Ok(buf)
}

pub fn ensure_spool_dir(spooldir: &str) -> io::Result<()> {
    let path = Path::new(spooldir);
    fs::create_dir_all(path)
}
