use std::{
    fs::{File, OpenOptions, Permissions, set_permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        io::{AsRawFd, OwnedFd},
    },
    path::{Path, PathBuf},
    process,
};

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
    if let Err(e) = fcntl(&fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)) {
        eprintln!("Failed to set close-on-exec flag for {}: {}", path.display(), e);
        process::exit(1); // TODO: I don't think this process exit is a good idea.
    }

    // Change ownership to current user and group
    if fchown(&fd, Some(getuid()), Some(getgid())).is_err() {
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
pub fn lock_file(fd: OwnedFd) -> bool {
    Flock::lock(fd, FlockArg::LockExclusive).is_ok()
}

#[derive(Debug)]
pub struct Timestamp {
    pub year: i32,
    pub month: u32,
    pub day_of_month: u32,
}

pub fn update_timestamp_file(fd: OwnedFd, year: i32, month: u32, day_of_month: u32) {
    let mut file = File::from(fd);

    file.set_len(0).unwrap(); // Truncate the file to overwrite existing contents

    writeln!(file, "{:04}{:02}{:02}", year, month, day_of_month).unwrap();
}

pub fn read_timestamp_file(fd: &OwnedFd) -> io::Result<Timestamp> {
    let cloned_fd = fd.try_clone()?;

    let mut file = File::from(cloned_fd);
    let mut buf = [0u8; 8];

    file.read(&mut buf[..])?;

    let ts = Timestamp {
        year: i32::from_le_bytes(buf[0..4].try_into().expect("slice len 4")),
        month: u16::from_le_bytes(buf[4..6].try_into().expect("slice len 2")) as u32,
        day_of_month: u16::from_le_bytes(buf[6..8].try_into().expect("slice len 2")) as u32,
    };

    Ok(ts)
}
