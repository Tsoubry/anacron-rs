use std::{
    fs::{OpenOptions, Permissions, set_permissions},
    io,
    os::{
        fd::{AsFd, FromRawFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            io::{AsRawFd, OwnedFd},
        },
    },
    path::Path,
    process,
};

use nix::{
    fcntl::{FcntlArg, FdFlag, Flock, FlockArg, fcntl},
    unistd::{fchown, getgid, getuid},
};

pub fn open_tsfile(spooldir: &str, ident: &str) {
    let path = Path::new(spooldir).join(ident);

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&path)
        .unwrap(); // TODO: proper handling. 

    let fd = OwnedFd::try_from(file).unwrap(); // TODO: no unwrap

    // Set close-on-exec flag
    if let Err(e) = fcntl(fd.as_raw_fd(), FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)) {
        eprintln!("Failed to set close-on-exec flag for {}: {}", path.display(), e);
        process::exit(1); // TODO: I don't think this process exit is a good idea.
    }

    // Change ownership to current user and group
    if fchown(fd.as_raw_fd(), Some(getuid()), Some(getgid())).is_err() {
        eprintln!("Can't chown timestamp file {}", path.display());
        process::exit(1);
    }

    // Set file permissions to 0600
    if let Err(e) = set_permissions(&path, Permissions::from_mode(0o600)) {
        eprintln!("Can't chmod timestamp file {}: {}", path.display(), e);
        process::exit(1);
    }
}

/// Attempts to put an exclusive `fcntl()` lock on file `fd`.
/// Returns `true` on success, `false` on failure (if lock is already held).
fn lock_file(fd: OwnedFd) -> bool {
    let lock = Flock::lock(fd, FlockArg::LockExclusive);

    lock.is_ok()
}
