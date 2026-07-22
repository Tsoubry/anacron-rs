use std::{
    env,
    fs::{DirBuilder, File, OpenOptions, Permissions, set_permissions},
    io::{self, Read as _, Seek as _, Write as _},
    os::{
        fd::BorrowedFd,
        unix::{
            fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
            io::OwnedFd,
        },
    },
    path::{Path, PathBuf},
    process,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use libc::{F_WRLCK, RAND_MAX, SEEK_SET, rand, srand};
use log::warn;
use nix::{
    errno::Errno,
    fcntl::{FcntlArg, FdFlag, fcntl},
    unistd::{fchown, getgid, getuid},
};

use crate::error::{CriticalError, ProcessResult};

#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum TsBuf {
    Buf([u8; 8]),
    Empty,
}

fn build_path(spooldir: &str, ident: &str) -> PathBuf {
    Path::new(spooldir).join(ident)
}

pub fn open_timestamp_file(spooldir: &str, ident: Rc<str>) -> ProcessResult<OwnedFd> {
    let path = build_path(spooldir, &Rc::clone(&ident));

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(|_| CriticalError::TsFileOpen(ident))?;

    let fd = OwnedFd::from(file);

    let _ = fcntl(&fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).map_err(|error| {
        CriticalError::TsFileCloseOnExec(path.to_str().map(Rc::<str>::from).unwrap_or_default(), error)
    })?;

    fchown(&fd, Some(getuid()), Some(getgid()))
        .map_err(|_| CriticalError::TsFileChown(path.to_str().map(Rc::<str>::from).unwrap_or_default()))?;

    set_permissions(&path, Permissions::from_mode(0o600)).map_err(|error| {
        CriticalError::TsFilePermissions(path.to_str().map(Rc::<str>::from).unwrap_or_default(), error)
    })?;

    Ok(fd)
}

// Attempts to put an exclusive `fcntl()` lock on file `fd`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "Safe downcast for low numbered flock args."
)]
#[cfg(target_os = "linux")]
pub fn lock_file(fd: BorrowedFd) -> ProcessResult<bool> {
    let flock = libc::flock {
        l_type: F_WRLCK as i16,
        l_start: 0,
        l_whence: SEEK_SET as i16,
        l_len: 0,
        l_pid: process::id().cast_signed(),
    };

    match fcntl(fd, FcntlArg::F_SETLK(&flock)) {
        Ok(_) => Ok(true),
        Err(errno) if errno != Errno::EACCES && errno != Errno::EAGAIN => Err(CriticalError::Fcntl),
        Err(_) => Ok(false),
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "Safe downcast for low numbered flock args."
)]
#[cfg(target_os = "freebsd")]
pub fn lock_file(fd: BorrowedFd) -> ProcessResult<bool> {
    let flock = libc::flock {
        l_type: F_WRLCK as i16,
        l_start: 0,
        l_whence: SEEK_SET as i16,
        l_len: 0,
        l_pid: process::id().cast_signed(),
        l_sysid: 0,
    };

    match fcntl(fd, FcntlArg::F_SETLK(&flock)) {
        Ok(_) => Ok(true),
        Err(errno) if errno != Errno::EACCES && errno != Errno::EAGAIN => Err(CriticalError::Fcntl),
        Err(_) => Ok(false),
    }
}

pub fn update_timestamp_file(
    fd: OwnedFd,
    job_ident: Rc<str>,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    let mut file = File::from(fd);

    // Truncate the file to overwrite existing contents
    file.set_len(0)
        .map_err(|_| CriticalError::TsFileUpdate(Rc::clone(&job_ident)))?;

    // set file offset to 0 before writing (important)
    file.rewind()
        .map_err(|_| CriticalError::TsFileUpdate(Rc::clone(&job_ident)))?;

    writeln!(file, "{year:04}{month:02}{day_of_month:02}").map_err(|_| CriticalError::TsFileUpdate(job_ident))?;

    Ok(())
}

pub fn read_timestamp_file(fd: BorrowedFd) -> io::Result<TsBuf> {
    let cloned_fd = fd.try_clone_to_owned()?;

    let mut file = File::from(cloned_fd);
    let mut buf = [0_u8; 8];

    match file.read_exact(&mut buf) {
        Ok(()) => Ok(TsBuf::Buf(buf)),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(TsBuf::Empty), // empty or invalid file
        Err(err) => Err(err),
    }
}

pub fn ensure_spool_dir(spooldir: &str) -> io::Result<()> {
    let path = Path::new(spooldir);
    DirBuilder::new().recursive(true).mode(0o755).create(path)
}

pub fn ensure_utf8_locale() {
    let keys = ["LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE"];

    for key in keys {
        if let Some(value) = env::var_os(key) {
            let lower = value.to_ascii_lowercase();
            let lossy = lower.to_string_lossy();

            if lossy.trim().is_empty() {
                continue;
            }

            if lossy.contains("utf-8") || lossy.contains("utf8") || lossy.contains("utf_8") {
                return;
            }
        }
    }

    warn!("Non-UTF-8 locale detected. Note that for all parsing tasks UTF-8 is expected!");
}

pub fn seed_rng() {
    let now_micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();

    let pid = u128::from(process::id());

    let safe_seed_mod: u32 = (pid.saturating_add(now_micros) % 4_294_967_291) // Highest prime number below u32::MAX
        .try_into()
        .unwrap_or(u32::MIN);

    // SAFETY: init rng for libc randoms with a safe seed
    unsafe {
        srand(safe_seed_mod);
    }
}

// It's not worth the dependency to the rand crate for calculating only a single random.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "Division by zero is impossible due to (u32 + 1), divisor can't be 0 either."
)]
pub fn get_unbiased_rand(max_in: u32) -> u32 {
    let max = i32::try_from(max_in).unwrap_or_default();
    let divisor = RAND_MAX / max.saturating_add(1);

    loop {
        // SAFETY: generate a random number with libc
        let random_number = unsafe { rand() } / divisor;
        if random_number <= max {
            return random_number.cast_unsigned();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        error, fs, io,
        os::fd::AsFd as _,
        path::{Path, PathBuf},
    };

    use super::*;

    #[test]
    fn test_build_path() {
        let path = build_path("/var/spool/anacron", "cron.daily");
        assert_eq!(path, PathBuf::from("/var/spool/anacron/cron.daily"));
    }

    #[test]
    fn test_ensure_spool_dir_creates_directory() {
        let path = "/tmp/anacron-rs-test-spool-creates";
        drop(fs::remove_dir_all(path));
        assert!(ensure_spool_dir(path).is_ok());
        assert!(Path::new(path).is_dir());
        drop(fs::remove_dir_all(path));
    }

    #[test]
    fn test_ensure_spool_dir_is_idempotent() {
        let path = "/tmp/anacron-rs-test-spool-idempotent";
        drop(fs::remove_dir_all(path));
        assert!(ensure_spool_dir(path).is_ok());
        // Calling a second time on an existing directory must also succeed
        assert!(ensure_spool_dir(path).is_ok());
        drop(fs::remove_dir_all(path));
    }

    #[test]
    fn test_ensure_utf8_locale_does_not_panic() {
        ensure_utf8_locale();
    }

    #[test]
    fn test_read_timestamp_file() -> Result<(), Box<dyn error::Error>> {
        let fd = open_timestamp_file("tests", Rc::from("sample_spoolfile"))?;
        let buf = read_timestamp_file(fd.as_fd());

        let expected: Result<[u8; 8], _> = "20260611".as_bytes().try_into();

        match (buf, expected) {
            (Ok(got), Ok(exp)) => {
                assert_eq!(got, TsBuf::Buf(exp));
                Ok(())
            }
            _ => Err(Box::new(io::Error::other("Fail test!"))),
        }
    }

    #[test]
    fn test_unbiased_rand() {
        // Not many checks we can do, even rand with a seed isn't 100% idempotent depending on the machine that runs it.

        let max_in = 30;

        (0..100).for_each(|_| assert!(get_unbiased_rand(max_in) <= max_in));
    }

    #[test]
    fn test_update_and_read_timestamp_roundtrip() -> Result<(), Box<dyn error::Error>> {
        let spool_dir = "/tmp/anacron-rs-test-ts-roundtrip";
        let ident = "roundtrip-job";
        let file_path = format!("{spool_dir}/{ident}");

        drop(fs::remove_file(&file_path));
        drop(fs::create_dir_all(spool_dir));

        let fd = open_timestamp_file(spool_dir, Rc::from(ident))?;
        let before = read_timestamp_file(fd.as_fd())?;
        assert_eq!(before, TsBuf::Empty, "Newly created spool file should be empty");

        update_timestamp_file(fd, Rc::from(ident), 2025, 3, 15)?;

        let fd2 = open_timestamp_file(spool_dir, Rc::from(ident))?;
        let after = read_timestamp_file(fd2.as_fd())?;

        let expected: Result<[u8; 8], _> = b"20250315".as_slice().try_into();
        if let Ok(expected_buf) = expected {
            assert_eq!(after, TsBuf::Buf(expected_buf));
        }

        drop(fs::remove_file(file_path));

        Ok(())
    }
}
