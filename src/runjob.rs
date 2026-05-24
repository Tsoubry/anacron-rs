use std::process::Command;

use anyhow::{Context, Result};
use nix::errno::Errno;
use nix::sys::signal::{SigSet, SigmaskHow, sigprocmask};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::Pid;

use crate::global::State;
use crate::lock::{unlock, update_timestamp};

pub fn launch_job(state: &mut State, idx: usize) -> Result<()> {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(&state.jobs[idx].command).current_dir("/");

    if let Some(env_limit) = state.jobs[idx].prev_env_idx {
        for env in state.envs.iter().take(env_limit + 1) {
            if let Some((name, value)) = env.assign.split_once('=') {
                cmd.env(name, value);
            }
        }
    }

    let old_sigmask = state.old_sigmask;
    // SAFETY: pre_exec only manipulates signal mask for child process before exec.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(move || {
            sigprocmask(SigmaskHow::SIG_SETMASK, Some(&old_sigmask), None)
                .map_err(std::io::Error::other)?;
            Ok(())
        });
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn job `{}`", state.jobs[idx].ident))?;

    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap_or_default());
    state.jobs[idx].job_pid = Some(pid);
    state.running_jobs = state.running_jobs.saturating_add(1);
    state
        .logger
        .explain(&format!("Job `{}` started", state.jobs[idx].ident));

    Ok(())
}

pub fn tend_children(state: &mut State) -> Result<()> {
    for pos in 0..state.arranged_jobs.len() {
        let idx = state.arranged_jobs[pos];
        let Some(pid) = state.jobs[idx].job_pid else {
            continue;
        };

        match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
            Ok(WaitStatus::StillAlive) => {}
            Ok(WaitStatus::Exited(_, code)) => {
                state.jobs[idx].job_pid = None;
                state.running_jobs = state.running_jobs.saturating_sub(1);
                update_timestamp(state, idx)?;
                unlock(state, idx);
                if code == 0 {
                    state
                        .logger
                        .explain(&format!("Job `{}` terminated", state.jobs[idx].ident));
                } else {
                    state.logger.explain(&format!(
                        "Job `{}` terminated (exit status: {code})",
                        state.jobs[idx].ident
                    ));
                }
            }
            Ok(WaitStatus::Signaled(_, signal, _)) => {
                state.jobs[idx].job_pid = None;
                state.running_jobs = state.running_jobs.saturating_sub(1);
                update_timestamp(state, idx)?;
                unlock(state, idx);
                state.logger.complain(&format!(
                    "Job `{}` terminated due to signal {}",
                    state.jobs[idx].ident, signal as i32
                ));
            }
            Ok(_) => {}
            Err(Errno::ECHILD) => {
                state.jobs[idx].job_pid = None;
            }
            Err(err) => {
                return Err(anyhow::anyhow!("waitpid() error: {err}"));
            }
        }
    }

    Ok(())
}

pub fn setup_signal_handling() -> Result<SigSet> {
    let mut set = SigSet::empty();
    set.add(nix::sys::signal::Signal::SIGALRM);
    set.add(nix::sys::signal::Signal::SIGCHLD);
    set.add(nix::sys::signal::Signal::SIGUSR1);

    let mut old = SigSet::empty();
    sigprocmask(SigmaskHow::SIG_BLOCK, Some(&set), Some(&mut old)).context("sigprocmask error")?;

    Ok(old)
}

pub fn wait_signal() -> Result<nix::sys::signal::Signal> {
    let mut set = SigSet::empty();
    set.add(nix::sys::signal::Signal::SIGALRM);
    set.add(nix::sys::signal::Signal::SIGCHLD);
    set.add(nix::sys::signal::Signal::SIGUSR1);
    set.wait().context("sigwait error")
}
