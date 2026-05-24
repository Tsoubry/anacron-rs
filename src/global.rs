use std::fs::File;

use nix::sys::signal::SigSet;
use nix::unistd::Pid;

use crate::log::Logger;

pub const FAILURE_EXIT: u8 = 1;
pub const ANACRONTAB_DEFAULT: &str = "/etc/anacrontab";
pub const ANACRON_SPOOL_DIR_DEFAULT: &str = "/var/spool/anacron";

#[derive(Debug, Clone)]
pub struct Opts {
    pub serialize: bool,
    pub force: bool,
    pub update_only: bool,
    pub now: bool,
    pub no_daemon: bool,
    pub quiet: bool,
    pub testing_only: bool,
    pub anacrontab: String,
    pub spooldir: String,
    pub job_args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct EnvRec {
    pub assign: String,
}

#[derive(Debug)]
pub struct JobRec {
    pub period: i32,
    pub named_period: i32,
    pub delay: i32,
    pub ident: String,
    pub command: String,
    pub tab_line: i32,
    pub arg_num: i32,
    pub prev_env_idx: Option<usize>,
    pub timestamp_file: Option<File>,
    pub job_pid: Option<Pid>,
}

#[derive(Debug)]
pub struct State {
    pub logger: Logger,
    pub opts: Opts,
    pub start_sec: i64,
    pub day_now: i32,
    pub year: i32,
    pub month: i32,
    pub day_of_month: i32,
    pub range_start: i32,
    pub range_stop: i32,
    pub preferred_hour: i32,
    pub random_delay: i32,
    pub envs: Vec<EnvRec>,
    pub jobs: Vec<JobRec>,
    pub arranged_jobs: Vec<usize>,
    pub running_jobs: usize,
    pub old_sigmask: SigSet,
}
