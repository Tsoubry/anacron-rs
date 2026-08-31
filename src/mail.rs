// Sendmail support, closely mirroring cronie's anacron/runjob.c behavior:
// job output (stdout/stderr) is captured to a temporary file, and if the job produced any output
// (beyond the mail header), that file is mailed to the address configured via MAILTO.

use std::{
    env,
    ffi::{CStr, CString},
    fs::{self, File, OpenOptions},
    os::{
        fd::{AsFd as _, OwnedFd},
        unix::fs::OpenOptionsExt as _,
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::OnceLock,
};

use log::{info, warn};
use nix::{
    fcntl::{FcntlArg, FdFlag, fcntl},
    sys::stat::fstat,
    unistd::{
        ForkResult, User, Whence, dup2_stderr, dup2_stdin, dup2_stdout, execv, fork, geteuid, lseek, mkstemp, unlink,
        write,
    },
};

use crate::{
    error::{CriticalError, ProcessResult},
    scheduling::reset_old_sigmask,
    tabfile::Job,
};

pub const SENDMAIL: &str = "/usr/sbin/sendmail";

// Max length of email address strings (254 + '\0'), matches cronie's MAX_EMAILSTR.
const MAX_EMAILSTR: usize = 255;

static USERNAME: OnceLock<String> = OnceLock::new();

pub struct MailOutput {
    pub header_size: u64,
    pub input_fd: OwnedFd,
    pub mailto: Option<String>,
    pub output_fd: OwnedFd,
}

fn username() -> ProcessResult<String> {
    if let Some(name) = USERNAME.get() {
        return Ok(name.clone());
    }

    let user = User::from_uid(geteuid()).map_err(|_| CriticalError::Username)?;
    let name = user.ok_or(CriticalError::Username)?.name;

    // Ignore failure to set: another (single-threaded) call already raced us to it.
    drop(USERNAME.set(name.clone()));

    Ok(name)
}

fn get_hostname() -> String {
    let mut buf = [0_u8; 512];

    // SAFETY: `buf` is a valid, writable buffer of `buf.len()` bytes; gethostname(2) writes at
    // most that many bytes into it (truncating and not necessarily NUL-terminating on overflow).
    let result = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };

    if result != 0 {
        return String::from("unknown machine");
    }

    CStr::from_bytes_until_nul(&buf)
        .ok()
        .and_then(|cstr| cstr.to_str().ok())
        .map_or_else(|| String::from("unknown machine"), str::to_owned)
}

// Find the first `$NAME` or `${NAME}` env-var reference in `source`.
// Returns the byte offset of the '$' and the byte length of the whole token.
// Faithfully ported from cronie's `find_envvar()` in cronie_common.c, including its quirk of
// rejecting a digit as the first or second character of the variable name.
fn find_envvar(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let dollar_pos = source.find('$')?;
    let mut size: usize = 1;
    let mut waiting_close = false;
    let mut idx = dollar_pos.saturating_add(1);

    while let Some(&byte) = bytes.get(idx) {
        if byte == b'_' || byte.is_ascii_alphanumeric() {
            if size <= 2 && byte.is_ascii_digit() {
                return None;
            }
            size = size.saturating_add(1);
        } else if byte == b'{' {
            if size != 1 {
                return None;
            }
            size = size.saturating_add(1);
            waiting_close = true;
        } else if byte == b'}' {
            if (waiting_close && size == 2) || size == 1 {
                return None;
            }
            if waiting_close {
                size = size.saturating_add(1);
            }
            waiting_close = false;
            break;
        } else {
            break;
        }
        idx = idx.saturating_add(1);
    }

    if waiting_close { None } else { Some((dollar_pos, size)) }
}

fn envvar_name(token: &str) -> Option<&str> {
    let after_dollar = token.strip_prefix('$')?;

    if let Some(braced) = after_dollar.strip_prefix('{') {
        braced.strip_suffix('}')
    } else {
        Some(after_dollar)
    }
}

// Expand `$NAME`/`${NAME}` environment variable references in `source`.
// Returns `None` if the expanded result would exceed `MAX_EMAILSTR`, mirroring cronie's
// `expand_envvar()` "too big" failure mode.
fn expand_envvar(source: &str) -> Option<String> {
    let mut result = String::new();
    let mut remaining = source;

    while let Some((start, len)) = find_envvar(remaining) {
        let prefix = remaining.get(..start)?;
        if result.len().saturating_add(prefix.len()).saturating_add(1) > MAX_EMAILSTR {
            return None;
        }
        result.push_str(prefix);

        let end = start.saturating_add(len);
        let token = remaining.get(start..end)?;

        if let Some(name) = envvar_name(token)
            && let Ok(value) = env::var(name)
        {
            if result.len().saturating_add(value.len()).saturating_add(1) > MAX_EMAILSTR {
                return None;
            }
            result.push_str(&value);
        }

        remaining = remaining.get(end..)?;
    }

    if result.len().saturating_add(remaining.len()).saturating_add(1) > MAX_EMAILSTR {
        return None;
    }
    result.push_str(remaining);

    Some(result)
}

fn resolve_address(key: &str) -> ProcessResult<String> {
    match env::var(key) {
        Ok(raw) => {
            if let Some(expanded) = expand_envvar(&raw) {
                Ok(expanded)
            } else {
                warn!("The environment variable '{key}' could not be expanded. The non-expanded value will be used.");
                Ok(raw)
            }
        }
        Err(_) => username(),
    }
}

fn temp_file_template() -> PathBuf {
    let tmpdir_var = env::var_os("TMPDIR").filter(|value| !value.is_empty());
    let tmpdir = tmpdir_var.as_deref().map_or_else(|| Path::new("/tmp"), Path::new);
    tmpdir.join("anacronXXXXXX")
}

fn cloexec(fd: &OwnedFd) -> ProcessResult<()> {
    fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))
        .map(drop)
        .map_err(|_| CriticalError::MailTempFile(Rc::from("Can't set close-on-exec flag")))
}

// Open a temporary file for a job's mail output and return (write_fd, read_fd), matching
// cronie's `temp_file()`: the file is unlinked right away so it disappears once both file
// descriptors are closed.
fn create_temp_file() -> ProcessResult<(OwnedFd, OwnedFd)> {
    let template = temp_file_template();

    let (output_fd, path) = mkstemp(&template)
        .map_err(|_| CriticalError::MailTempFile(Rc::from("Can't open temporary file for writing")))?;

    let input_fd = File::open(&path)
        .map(OwnedFd::from)
        .map_err(|_| CriticalError::MailTempFile(Rc::from("Can't open temporary file for reading")))?;

    unlink(&path).map_err(|_| CriticalError::MailTempFile(Rc::from("Can't unlink temporary file")))?;

    cloexec(&output_fd)?;
    cloexec(&input_fd)?;

    Ok((output_fd, input_fd))
}

pub fn file_size(fd: &OwnedFd) -> ProcessResult<u64> {
    let stat = fstat(fd).map_err(|_| CriticalError::MailTempFile(Rc::from("Can't fstat temporary file")))?;
    Ok(stat.st_size.try_into().unwrap_or(0))
}

// Prepare a job's mail capture, mirroring the mail-related section of cronie's `launch_job()`.
// Returns `None` when `NO_MAIL_OUTPUT` is set (mailing disabled for this job).
pub fn prepare_job_mail(job: &Job) -> ProcessResult<Option<MailOutput>> {
    let no_mail_output = env::var("NO_MAIL_OUTPUT").is_ok_and(|value| !value.is_empty());
    if no_mail_output {
        return Ok(None);
    }

    let mailto_address = resolve_address("MAILTO")?;
    let mailfrom = resolve_address("MAILFROM")?;
    let hostname = get_hostname();

    let (output_fd, input_fd) = create_temp_file()?;

    let header = format!(
        "From: Anacron <{mailfrom}>\n\
         To: {mailto_address}\n\
         MIME-Version: 1.0\n\
         Content-Type: text/plain; charset=\"UTF-8\"\n\
         Content-Transfer-Encoding: 8bit\n\
         Subject: Anacron job '{}' on {hostname}\n\n",
        job.identifier
    );

    write(&output_fd, header.as_bytes())
        .map(drop)
        .map_err(|_| CriticalError::MailHeaderWrite)?;

    let mailto = if mailto_address.is_empty() {
        None
    } else {
        Some(mailto_address)
    };

    Ok(Some(MailOutput {
        output_fd,
        input_fd,
        mailto,
        header_size: header.len().try_into().unwrap_or(u64::MAX),
    }))
}

// Redirect the job's own stdout/stderr into its mail buffer, called from within the forked job
// child right before it execs the job's command.
pub fn redirect_job_output(mail: MailOutput) -> ProcessResult<()> {
    dup2_stdout(&mail.output_fd).map_err(|_| CriticalError::Dup2)?;
    dup2_stderr(&mail.output_fd).map_err(|_| CriticalError::Dup2)?;

    drop(mail);

    Ok(())
}

fn redirect_to_dev_null(redirect: impl Fn(&File) -> nix::Result<()>) -> ProcessResult<()> {
    let devnull = OpenOptions::new()
        .write(true)
        .mode(0o0)
        .open("/dev/null")
        .map_err(|_| CriticalError::Dup2)?;

    redirect(&devnull).map_err(|_| CriticalError::Dup2)
}

fn run_mailer(input_fd: OwnedFd, output_fd: OwnedFd, mailto: &CString) -> ProcessResult<()> {
    dup2_stdin(&input_fd).map_err(|_| CriticalError::Dup2)?;
    lseek(input_fd.as_fd(), 0, Whence::SeekSet)
        .map(drop)
        .map_err(|_| CriticalError::Lseek)?;

    reset_old_sigmask()?;

    redirect_to_dev_null(|devnull| dup2_stdout(devnull))?;
    redirect_to_dev_null(|devnull| dup2_stderr(devnull))?;

    drop(input_fd);
    drop(output_fd);

    let sendmail = CString::new(SENDMAIL).map_err(|_| CriticalError::MailAddress)?;
    let flag_from = CString::new("-FAnacron").map_err(|_| CriticalError::MailAddress)?;
    let flag_odi = CString::new("-odi").map_err(|_| CriticalError::MailAddress)?;

    execv(&sendmail, &[&sendmail, &flag_from, &flag_odi, mailto])
        .map(drop)
        .map_err(|_| CriticalError::ExeclRun)
}

// Fork and exec the mail transport agent to send a job's captured output, mirroring cronie's
// `launch_mailer()`. Takes ownership of the job's mail output file descriptors: they are always
// closed by the time this function returns in the parent, matching the original's unconditional
// `xclose()` calls at the end of `tend_job()`.
pub fn launch_mailer(job: &Job, mail: MailOutput, running_mailers: &mut usize) -> ProcessResult<()> {
    let MailOutput {
        output_fd,
        input_fd,
        mailto,
        ..
    } = mail;

    let Some(mailto_address) = mailto else {
        info!("Empty MAILTO set, not mailing output");
        return Ok(());
    };

    if fs::metadata(SENDMAIL).is_err() {
        warn!("Can't find sendmail at {SENDMAIL}, not mailing output");
        return Ok(());
    }

    let Ok(mailto_cstr) = CString::new(mailto_address) else {
        warn!(
            "Invalid MAILTO address for job `{}`, not mailing output",
            job.identifier
        );
        return Ok(());
    };

    // SAFETY: forking to spawn the mail transport agent; mirrors the job fork in
    // `scheduling::launch_job`, no other threads exist in this single-threaded program.
    match unsafe { fork() }.map_err(|_| CriticalError::Fork)? {
        ForkResult::Child => run_mailer(input_fd, output_fd, &mailto_cstr)?,
        ForkResult::Parent { child } => {
            job.mailer_pid.set(Some(child));
            *running_mailers = running_mailers.saturating_add(1);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_envvar_plain() {
        assert_eq!(find_envvar("hello $VAR world"), Some((6, 4)));
        assert_eq!(find_envvar("no vars here"), None);
    }

    #[test]
    fn test_find_envvar_braced() {
        assert_eq!(find_envvar("x=${VAR}y"), Some((2, 6)));
    }

    #[test]
    fn test_find_envvar_rejects_leading_digit() {
        assert_eq!(find_envvar("$1foo"), None);
        assert_eq!(find_envvar("${1foo}"), None);
    }

    #[test]
    fn test_find_envvar_unterminated_brace() {
        assert_eq!(find_envvar("${VAR"), None);
    }

    #[test]
    fn test_envvar_name() {
        assert_eq!(envvar_name("$VAR"), Some("VAR"));
        assert_eq!(envvar_name("${VAR}"), Some("VAR"));
        assert_eq!(envvar_name("VAR"), None);
    }

    #[test]
    fn test_expand_envvar_substitutes_value() {
        // SAFETY: single-threaded test, no concurrent env access.
        unsafe {
            env::set_var("ANACRON_RS_TEST_MAIL_VAR", "world");
        }
        assert_eq!(
            expand_envvar("hello ${ANACRON_RS_TEST_MAIL_VAR}!"),
            Some(String::from("hello world!"))
        );
        assert_eq!(
            expand_envvar("hello $ANACRON_RS_TEST_MAIL_VAR!"),
            Some(String::from("hello world!"))
        );
        // SAFETY: single-threaded test, no concurrent env access.
        unsafe {
            env::remove_var("ANACRON_RS_TEST_MAIL_VAR");
        }
    }

    #[test]
    fn test_expand_envvar_missing_var_becomes_empty() {
        // SAFETY: single-threaded test, no concurrent env access.
        unsafe {
            env::remove_var("ANACRON_RS_TEST_MAIL_MISSING");
        }
        assert_eq!(
            expand_envvar("a$ANACRON_RS_TEST_MAIL_MISSING/b"),
            Some(String::from("a/b"))
        );
    }

    #[test]
    fn test_expand_envvar_no_vars_passthrough() {
        assert_eq!(expand_envvar("plain string"), Some(String::from("plain string")));
    }

    #[test]
    fn test_expand_envvar_too_long_fails() {
        let huge = "a".repeat(300);
        assert_eq!(expand_envvar(&huge), None);
    }

    #[test]
    fn test_get_hostname_does_not_panic() {
        let _ = get_hostname();
    }
}
