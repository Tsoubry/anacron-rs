use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Timelike};
use nix::errno::Errno;
use nix::sys::stat::{Mode, fchmod};

use crate::global::State;
use crate::gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year};

pub fn consider_job(state: &mut State, idx: usize) -> Result<bool> {
    let ident = state.jobs[idx].ident.clone();
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&ident)
        .with_context(|| format!("Can't open timestamp file for job {ident}"))?;

    fchmod(&file, Mode::from_bits_truncate(0o600)).ok();

    let mut ts = [0_u8; 8];
    let read_len = file
        .read(&mut ts)
        .with_context(|| format!("Error reading timestamp file {ident}"))?;

    if !state.opts.force && read_len == 8 {
        let day_delta = state.day_now - parse_timestamp_daynum(&ts).unwrap_or(0);

        if day_delta >= 0 && day_delta < state.jobs[idx].period {
            return Ok(false);
        }

        if state.jobs[idx].named_period != 0 {
            let (period, bypass) = match state.jobs[idx].named_period {
                1 => (days_last_month(), days_this_month()),
                2 => (days_last_year(), days_this_year()),
                3 => (1, 1),
                4 => (7, 7),
                other => {
                    bail!(
                        "Unknown named period for {} ({other})",
                        state.jobs[idx].ident
                    )
                }
            };

            if day_delta < period && day_delta != bypass {
                return Ok(false);
            }
        }

        let job_time = state.start_sec + i64::from(state.jobs[idx].delay) * 60;
        let local = DateTime::<chrono::Local>::from(
            UNIX_EPOCH + Duration::from_secs(job_time.max(0) as u64),
        );

        if !state.opts.now
            && state.preferred_hour != -1
            && local.hour() as i32 != state.preferred_hour
        {
            return Ok(false);
        }

        if !state.opts.now
            && state.range_start != -1
            && state.range_stop != -1
            && ((local.hour() as i32) < state.range_start
                || (local.hour() as i32) >= state.range_stop)
        {
            return Ok(false);
        }
    }

    if try_lock(file.as_raw_fd())? {
        state.jobs[idx].timestamp_file = Some(file);
        Ok(true)
    } else {
        state.logger.explain(&format!(
            "Job `{}` locked by another anacron - skipping",
            state.jobs[idx].ident
        ));
        Ok(false)
    }
}

pub fn update_timestamp(state: &mut State, idx: usize) -> Result<()> {
    let stamp = format!(
        "{:04}{:02}{:02}\n",
        state.year, state.month, state.day_of_month
    );
    let ident = state.jobs[idx].ident.clone();

    let file = state.jobs[idx]
        .timestamp_file
        .as_mut()
        .with_context(|| format!("missing timestamp lock for {ident}"))?;

    file.seek(SeekFrom::Start(0))
        .with_context(|| format!("Can't lseek timestamp file for job {ident}"))?;
    file.write_all(stamp.as_bytes())
        .with_context(|| format!("Can't write timestamp file for job {ident}"))?;
    file.set_len(9)
        .with_context(|| format!("ftruncate error for {ident}"))?;

    Ok(())
}

pub fn unlock(state: &mut State, idx: usize) {
    state.jobs[idx].timestamp_file = None;
}

pub fn fake_job(state: &mut State, idx: usize) -> Result<()> {
    let ident = state.jobs[idx].ident.clone();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&ident)
        .with_context(|| format!("Can't open timestamp file for job {ident}"))?;

    state.jobs[idx].timestamp_file = Some(file);
    let result = update_timestamp(state, idx);
    unlock(state, idx);
    result
}

fn parse_timestamp_daynum(ts: &[u8; 8]) -> Option<i32> {
    let stamp = std::str::from_utf8(ts).ok()?;
    let year = stamp[0..4].parse::<i32>().ok()?;
    let month = stamp[4..6].parse::<i32>().ok()?;
    let day = stamp[6..8].parse::<i32>().ok()?;
    day_num(year, month, day)
}

fn try_lock(fd: i32) -> Result<bool> {
    let mut fl = libc::flock {
        l_type: libc::F_WRLCK as i16,
        l_whence: libc::SEEK_SET as i16,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };

    // SAFETY: fd is open and fl points to initialized memory.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETLK, &mut fl as *mut libc::flock) };

    if rc == 0 {
        return Ok(true);
    }

    match Errno::last() {
        Errno::EACCES | Errno::EAGAIN => Ok(false),
        err => Err(anyhow::anyhow!("fcntl lock failed: {err}")),
    }
}
