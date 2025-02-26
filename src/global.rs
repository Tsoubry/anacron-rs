// use std::{
//     os::fd::RawFd,
//     process::exit,
//     sync::{Arc, Mutex},
// };

// use nix::libc::pid_t;

// const FAILURE_EXIT: i32 = 1;
// const MAX_MSG: usize = 150;

// /// Equivalent of the "named periods"
// ///   1 -> monthly
// ///   2 -> yearly
// ///   3 -> daily
// ///   4 -> weekly
// #[derive(Debug, Clone, Copy, PartialEq)]
// enum NamedPeriod {
//     Monthly = 1,
//     Yearly = 2,
//     Daily = 3,
//     Weekly = 4,
//     Unknown = 255,
// }

// /// Represents one environment assignment `VAR=VALUE` from anacrontab
// #[derive(Debug)]
// struct EnvRec {
//     assign: String,
// }

// /// Represents one job line from anacrontab
// #[derive(Debug)]
// struct JobRec {
//     period: i32, // e.g. 7, 30, etc.
//     named_period: NamedPeriod,
//     delay: i32,      // in minutes
//     ident: String,   // "daily", "testjob", etc.
//     command: String, // shell command
//     mailto: Option<String>,
//     no_mail_output: bool,

//     // Original line info
//     tab_line: i32,
//     arg_num: i32,

//     // For runtime / child mgmt:
//     timestamp_fd: Option<RawFd>,
//     input_fd: Option<RawFd>,
//     output_fd: Option<RawFd>,
//     mail_header_size: u64,
//     job_pid: Option<pid_t>,
//     mailer_pid: Option<pid_t>,
//     drop_job: bool,

//     // last env record pointer (in C version). We'll store index or pointer in Rust.
//     prev_env_index: Option<usize>,
// }

// /// The "global" configuration / program state
// #[derive(Debug)]
// struct ProgramState {
//     primary_pid: pid_t,
//     program_name: String,
//     anacrontab: String,
//     spooldir: String,

//     // Command-line boolean flags
//     serialize: bool,
//     force: bool,
//     update_only: bool,
//     now: bool,
//     no_daemon: bool,
//     quiet: bool,
//     testing_only: bool,

//     // "day_now" is the day number according to day_num() at startup
//     day_now: i32,
//     year: i32,
//     month: i32,
//     day_of_month: i32,

//     // Are we in background
//     in_background: bool,

//     // The environment records
//     env_recs: Vec<EnvRec>,
//     // The jobs read from anacrontab
//     job_recs: Vec<JobRec>,

//     // After we decide which jobs to run, we store them in an array
//     job_array: Vec<usize>, // indices into job_recs
//     njobs: usize,

//     // number of running job children, number of running mailers
//     running_jobs: usize,
//     running_mailers: usize,

//     // Some counters
//     complaints: usize,

//     start_sec: i64, // seconds since epoch when started

//     range_start: i32,
//     range_stop: i32,
//     preferred_hour: i32,

//     job_args: Vec<String>,

//     // random added delay
//     random_number: i32,
// }

// // alternative lazy static?
// lazy_static::lazy_static! {
//     static ref GLOBAL_STATE: Arc<Mutex<ProgramState>> = Arc::new(Mutex::new(
//         ProgramState {
//             primary_pid: 0,
//             program_name: "".to_owned(),
//             anacrontab: "".to_owned(),
//             spooldir: "".to_owned(),
//             serialize: false,
//             force: false,
//             update_only: false,
//             now: false,
//             no_daemon: false,
//             quiet: false,
//             testing_only: false,
//             day_now: 0,
//             year: 0,
//             month: 0,
//             day_of_month: 0,
//             in_background: false,
//             env_recs: vec![],
//             job_recs: vec![],
//             job_array: vec![],
//             njobs: 0,
//             running_jobs: 0,
//             running_mailers: 0,
//             complaints: 0,
//             start_sec: 0,
//             range_start: -1,
//             range_stop: -1,
//             preferred_hour: -1,
//             job_args: vec![],
//             random_number: 0,
//         }
//     ));
// }
