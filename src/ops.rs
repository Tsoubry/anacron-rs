use std::{
    fs::{File, OpenOptions, Permissions, set_permissions},
    io,
    io::Write,
    os::{
        fd::{AsFd, FromRawFd, IntoRawFd},
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            io::{AsRawFd, OwnedFd},
        },
    },
    path::{Path, PathBuf},
    process,
};

use log::info;
use nix::{
    fcntl::{FcntlArg, FdFlag, Flock, FlockArg, fcntl},
    unistd::{fchown, getgid, getuid},
};

fn build_path(spooldir: &str, ident: &str) -> PathBuf {
    Path::new(spooldir).join(ident)
}

pub fn open_timestamp_file(spooldir: &str, ident: &str) -> OwnedFd {
    let path = build_path(spooldir, ident);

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

    fd
}

/// Attempts to put an exclusive `fcntl()` lock on file `fd`.
fn lock_file(fd: OwnedFd) -> bool {
    Flock::lock(fd, FlockArg::LockExclusive).is_ok()
}

fn update_timestamp_file(fd: OwnedFd, year: i32, month: u32, day_of_month: u32) {
    let mut file = File::from(fd);

    let _ = file.set_len(0).unwrap(); // Truncate the file to overwrite existing contents

    writeln!(file, "{:04}{:02}{:02}", year, month, day_of_month).unwrap();
}

pub fn fake_job(spooldir: &str, ident: &str, year: i32, month: u32, day_of_month: u32) {
    // no locking needed
    let fd = open_timestamp_file(spooldir, ident);
    update_timestamp_file(fd, year, month, day_of_month);
    info!(
        "Updated timestamp for job '{ident}' to {:04}{:02}{:02}",
        year, month, day_of_month
    );
}
