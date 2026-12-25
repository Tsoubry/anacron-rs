use std::{cell::Cell, cmp::Ordering, fs::read_to_string, iter, os::fd::OwnedFd, rc::Rc, str::FromStr};

use log::{debug, warn};
use nix::unistd::Pid;

use crate::{
    cli::{CliArgs, PROGRAM_NAME_UPPER},
    error::{CriticalError, ProcessResult},
    gregor::Start,
    ops::get_unbiased_rand,
    scheduling::consider_job,
};

const MAX_HOUR: u32 = 24;

#[derive(Debug, PartialEq)]
pub enum Period {
    Daily,
    Days(u32),
    Monthly,
    Weekly,
    Yearly,
}

pub struct PeriodParseError;

impl FromStr for Period {
    type Err = PeriodParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "@daily" => Ok(Period::Daily),
            "@weekly" => Ok(Period::Weekly),
            "@monthly" => Ok(Period::Monthly),
            "@yearly" | "@annually" | "@annualy" => Ok(Period::Yearly), // include backwards compat misspelling
            _ => value.parse::<u32>().map(Period::Days).map_err(|_| PeriodParseError),
        }
    }
}

pub type EnvVars = Box<[String]>;

pub struct Job {
    pub arg_num: isize,
    pub command: String,
    pub delay: u32,
    pub env_variables_stop_at: usize,
    pub file_descriptor: Cell<Option<OwnedFd>>,
    pub identifier: Rc<str>,
    pub period: Period,
    pub pid: Cell<Option<Pid>>,
    pub tab_line: usize,
}

pub struct Anacrontab {
    pub jobs: Vec<Job>,
    pub max_random_delay: Option<u32>,
    pub preferred_hour: Option<u32>,
    pub start_hours: Option<u32>,
    pub start_hours_end: Option<u32>,
}

impl Anacrontab {
    pub fn arrange_jobs(mut self, cli_args: &CliArgs, start: &Start) -> ProcessResult<Box<[Job]>> {
        let mut idx = 0;

        while idx < self.jobs.len() {
            #[allow(
                clippy::indexing_slicing,
                reason = "Bounds checking is not needed because idx is always smaller than the vector length."
            )]
            let job = &self.jobs[idx];

            let job_fd = consider_job(
                job,
                cli_args,
                start,
                self.preferred_hour,
                self.start_hours,
                self.start_hours_end,
            )?;

            if job.arg_num != -1 && (cli_args.update_only || cli_args.testing_only || job_fd.is_some()) {
                idx = idx.saturating_add(1);
                debug!("Setting file descriptor for job {}: {:?}", job.identifier, job_fd);
                job.file_descriptor.set(job_fd);
            } else {
                let _ = self.jobs.swap_remove(idx);
            }
        }

        self.sort_jobs(cli_args.now);

        Ok(self.jobs.into_boxed_slice())
    }

    fn sort_jobs(&mut self, now: bool) {
        self.jobs
            .sort_unstable_by(|job1, job2| execution_order(job1, job2, now));
    }
}

fn parse_start_hours(line: &str) -> Option<(u32, u32)> {
    let mut splitted = line.split('-');

    if let Some(start) = splitted.next().and_then(|str| str.parse().ok())
        && let Some(end) = splitted.next().and_then(|str| str.parse().ok())
        && end > start
        && end <= MAX_HOUR
    {
        return Some((start, end));
    }

    None
}

fn parse_env_var(line: &str, tab: &mut Anacrontab) -> bool {
    if let Some((raw_key, value)) = line.split_once('=')
        && !raw_key.trim().is_empty()
        && !raw_key.trim().contains(char::is_whitespace)
    {
        match raw_key.trim() {
            "RANDOM_DELAY" => {
                // Larger values can't be used by the random number generator.
                if let Ok(parsed) = value.parse::<u32>()
                    && i32::try_from(parsed).is_ok()
                {
                    tab.max_random_delay = Some(parsed);
                } else {
                    return false;
                }
            }
            "START_HOURS_RANGE" => {
                if let Some(range) = parse_start_hours(value) {
                    (tab.start_hours, tab.start_hours_end) = (Some(range.0), Some(range.1));
                } else {
                    return false;
                }
            }
            "PREFERRED_HOUR" => {
                if let Ok(parsed) = value.parse::<u32>()
                    && parsed < 24
                {
                    tab.preferred_hour = Some(parsed);
                } else {
                    return false;
                }
            }
            "MAILTO" => {
                warn!("No mailing support in {PROGRAM_NAME_UPPER}, not mailing output");
            }
            _ => (),
        }

        return true;
    }

    false
}

fn parse_job(
    line: &str,
    tab_line: usize,
    job_args: Option<&[&str]>,
    env_variables_stop_at: usize,
    max_random_delay: Option<u32>,
) -> Option<Job> {
    let mut split_job = line.split_whitespace();

    if let Some(period_raw) = split_job.next()
        && let Some(delay_raw) = split_job.next()
        && let Some(id_raw) = split_job.next()
        && let Some(command) = split_job.next()
        && let Ok(period) = Period::from_str(period_raw)
    {
        let full_command = iter::once(command).chain(split_job).collect::<Box<[_]>>().join(" ");

        if let Ok(parsed_delay) = delay_raw.parse::<u32>() {
            let arg_num = match job_args {
                Some(jobs) => jobs
                    .iter()
                    .position(|job_arg| job_match(job_arg, id_raw))
                    .and_then(|x| isize::try_from(x).ok())
                    .unwrap_or(-1),
                None => 0, // No job args is equal to "*", so include all jobs with the same priority 0
            };

            if !valid_identifier(id_raw) {
                return None;
            }

            let random_delay = get_unbiased_rand(max_random_delay.unwrap_or(0));

            return Some(Job {
                period,
                delay: parsed_delay.saturating_add(random_delay),
                identifier: Rc::from(id_raw),
                command: full_command,
                pid: Cell::new(None),
                arg_num,
                tab_line,
                env_variables_stop_at,
                file_descriptor: Cell::new(None),
            });
        }
    }

    None
}

pub fn parse_anacrontab(path: &str, job_args: Option<&[&str]>) -> ProcessResult<(Anacrontab, EnvVars, bool)> {
    // Read in everything all at once on purpose. No point in using a bufreader.
    let input = read_to_string(path).map_err(|_| CriticalError::TabFile(Rc::from(path)))?;

    let mut tab = Anacrontab {
        max_random_delay: None,
        start_hours: None,
        start_hours_end: None,
        preferred_hour: None,
        jobs: Vec::new(),
    };

    let mut env_variables = Vec::with_capacity(10);
    let mut complained = false;
    let mut job_index_extra: Option<usize> = None;

    let has_backslash = |command: &str| -> bool { command.trim_end().ends_with('\\') };

    input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .filter_map(|(idx, line)| {
            if let Some(index) = job_index_extra {
                if let Some(job_to_update) = tab.jobs.get_mut(index) {
                    job_to_update.command.push_str(line);
                }
                if !has_backslash(line) {
                    job_index_extra = None;
                }
                return None;
            }
            if let Some(job) = parse_job(line, idx, job_args, env_variables.len(), tab.max_random_delay) {
                if has_backslash(&job.command) {
                    job_index_extra = Some(tab.jobs.len());
                }
                tab.jobs.push(job);
                return None;
            }
            if parse_env_var(line, &mut tab) {
                env_variables.push(line.to_string());
                return None;
            }

            Some((idx.saturating_add(1), line))
        })
        .for_each(|(line_number, line)| {
            // Remark: in the original anacron handling of errors happens differently and returns reg_err or reg_invalid
            // depending on the situation.
            warn!("Invalid syntax in {path} on line {line_number}: {line} - skipping this line");
            complained = true;
        });

    Ok((tab, env_variables.into_boxed_slice(), complained))
}

// Note that we can't implement traits like Ord/PartialOrd due to PartialEq being very strict, used in tests
// Follow the same methodology as the original anacron
fn execution_order(job1: &Job, job2: &Job, now: bool) -> Ordering {
    let mut ord = job1.arg_num.cmp(&job2.arg_num);
    if ord != Ordering::Equal && now {
        return ord;
    }

    ord = job1.delay.cmp(&job2.delay);
    if ord != Ordering::Equal {
        return ord;
    }

    job1.tab_line.cmp(&job2.tab_line)
}

pub fn get_environment_variables_slice(env_vars: &EnvVars, stop_at: usize) -> ProcessResult<&[String]> {
    env_vars.get(..stop_at).ok_or(CriticalError::EnvVarGet)
}

fn valid_identifier(raw_ident: &str) -> bool {
    raw_ident.chars().all(|char| char != '/' && !char.is_whitespace())
}

// Either an exact match or a wildcard match
fn job_match(job_arg: &str, identifier: &str) -> bool {
    let mut splitted = job_arg.split('*');

    if let Some(start) = splitted.next()
        && let Some(end) = splitted.next()
    {
        return identifier.starts_with(start) && identifier.ends_with(end);
    }

    job_arg == identifier
}

#[cfg(test)]
mod tests {

    use std::fmt;

    use super::*;

    #[allow(
        clippy::missing_fields_in_debug,
        reason = "Not every field needs to be in debug and this is just for tests."
    )]
    impl fmt::Debug for Job {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Job")
                .field("arg_num", &self.arg_num)
                .field("identifier", &self.identifier)
                .field("command", &self.command)
                .field("period", &self.period)
                .field("delay", &self.delay)
                .field("identifier", &self.identifier)
                .finish()
        }
    }

    impl PartialEq for Job {
        fn eq(&self, other: &Self) -> bool {
            self.arg_num == other.arg_num
                && self.identifier == other.identifier
                && self.command == other.command
                && self.period == other.period
                && self.delay == other.delay
                && self.tab_line == other.tab_line
                && self.env_variables_stop_at == other.env_variables_stop_at
        }
    }

    #[test]
    fn test_parse_start_hours() {
        assert_eq!(parse_start_hours("6-14"), Some((6, 14)));
        assert_eq!(parse_start_hours("14-6"), None);
        assert_eq!(parse_start_hours("abc"), None);
        assert_eq!(parse_start_hours("0-24"), Some((0, 24)));
        assert_eq!(parse_start_hours("30-40"), None);
        assert_eq!(parse_start_hours("6-25"), None);
        assert_eq!(parse_start_hours("2147483648-0"), None);
        assert_eq!(parse_start_hours("6-4294967302"), None);
    }

    #[test]
    fn test_parse_env_var() {
        let mut tab = Anacrontab {
            jobs: Vec::new(),
            max_random_delay: None,
            preferred_hour: None,
            start_hours: None,
            start_hours_end: None,
        };

        assert!(parse_env_var("RANDOM_DELAY=30", &mut tab));
        assert_eq!(tab.max_random_delay, Some(30));

        assert!(parse_env_var("START_HOURS_RANGE=6-14", &mut tab));
        assert_eq!(tab.start_hours, Some(6));
        assert_eq!(tab.start_hours_end, Some(14));

        assert!(parse_env_var("PREFERRED_HOUR=10", &mut tab));
        assert_eq!(tab.preferred_hour, Some(10));

        assert!(!parse_env_var("PREFERRED_HOUR=24", &mut tab));
        assert!(!parse_env_var("START_HOURS_RANGE=14-6", &mut tab));
        assert!(!parse_env_var("START_HOURS_RANGE=30-40", &mut tab));
        assert!(!parse_env_var("RANDOM_DELAY=2147483648", &mut tab));
        assert_eq!(tab.max_random_delay, Some(30));
        assert!(parse_env_var("RANDOM_DELAY=2147483647", &mut tab));
    }

    #[test]
    fn test_parse_env_var_exact_names() {
        let mut tab = Anacrontab {
            jobs: Vec::new(),
            max_random_delay: None,
            preferred_hour: None,
            start_hours: None,
            start_hours_end: None,
        };

        assert!(parse_env_var("RANDOM_DELAY_MAX=30m", &mut tab));
        assert!(parse_env_var("START_HOURS_RANGE_OLD=30-40", &mut tab));
        assert!(parse_env_var("PREFERRED_HOURS=5", &mut tab));
        assert_eq!(tab.max_random_delay, None);
        assert_eq!(tab.start_hours, None);
        assert_eq!(tab.preferred_hour, None);

        // A job line with an unknown macro must not be mistaken for an assignment.
        assert!(!parse_env_var("@bogus 0 job touch x=1", &mut tab));
    }

    #[test]
    fn test_period_parse() {
        assert_eq!(Period::from_str("@monthly").ok(), Some(Period::Monthly));
        assert!(Period::from_str("@monthlyXYZ").is_err());
        assert!(Period::from_str("@daily_").is_err());
        assert!(Period::from_str("@bogus").is_err());
    }

    #[test]
    fn test_valid_identifier() {
        assert!(valid_identifier("cron.daily"));
        assert!(!valid_identifier("cron/daily"));
        assert!(!valid_identifier("cron daily"));
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "Many lines are due to large test.")]
    fn test_sort_jobs() {
        let mut tab = Anacrontab {
            max_random_delay: None,
            start_hours: None,
            start_hours_end: None,
            preferred_hour: None,
            jobs: vec![
                Job {
                    period: Period::Daily,
                    delay: 20,
                    identifier: Rc::from("job3"),
                    command: String::from("command3"),
                    pid: Cell::new(None),
                    arg_num: 0,
                    tab_line: 2,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                },
                Job {
                    period: Period::Daily,
                    delay: 10,
                    identifier: Rc::from("job1"),
                    command: String::from("command1"),
                    pid: Cell::new(None),
                    arg_num: 0,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                },
                Job {
                    period: Period::Daily,
                    delay: 10,
                    identifier: Rc::from("job2"),
                    command: String::from("command2"),
                    pid: Cell::new(None),
                    arg_num: 0,
                    tab_line: 1,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                },
                Job {
                    period: Period::Weekly,
                    delay: 35,
                    identifier: Rc::from("job5"),
                    command: String::from("command5"),
                    pid: Cell::new(None),
                    arg_num: 3,
                    tab_line: 3,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                },
                Job {
                    period: Period::Monthly,
                    delay: 25,
                    identifier: Rc::from("job4"),
                    command: String::from("command4"),
                    pid: Cell::new(None),
                    arg_num: 2,
                    tab_line: 4,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                },
            ],
        };

        // Test sorting without now flag
        tab.sort_jobs(true);

        // Jobs should be sorted by delay first, then by tab_line
        assert_eq!(tab.jobs.first().map(|job| job.identifier.as_ref()), Some("job1"));
        assert_eq!(tab.jobs.get(1).map(|job| job.identifier.as_ref()), Some("job2"));
        assert_eq!(tab.jobs.get(2).map(|job| job.identifier.as_ref()), Some("job3"));
        assert_eq!(tab.jobs.get(3).map(|job| job.identifier.as_ref()), Some("job4"));
        assert_eq!(tab.jobs.get(4).map(|job| job.identifier.as_ref()), Some("job5"));

        // Test with different arg_num values and now flag
        tab.jobs = vec![
            Job {
                period: Period::Daily,
                delay: 5,
                identifier: Rc::from("job_high_priority"),
                command: String::from("command"),
                pid: Cell::new(None),
                arg_num: 0,
                tab_line: 5,
                env_variables_stop_at: 0,
                file_descriptor: Cell::new(None),
            },
            Job {
                period: Period::Daily,
                delay: 1,
                identifier: Rc::from("job_low_priority"),
                command: String::from("command"),
                pid: Cell::new(None),
                arg_num: 1,
                tab_line: 0,
                env_variables_stop_at: 0,
                file_descriptor: Cell::new(None),
            },
        ];

        tab.sort_jobs(true);

        // With now=true, arg_num takes precedence
        assert_eq!(
            tab.jobs.first().map(|job| job.identifier.as_ref()),
            Some("job_high_priority")
        );
        assert_eq!(
            tab.jobs.get(1).map(|job| job.identifier.as_ref()),
            Some("job_low_priority")
        );
    }

    #[test]
    fn test_parsejob() {
        let jobs_results = [
            (
                "7	10	cron.weekly	run-parts --report /etc/cron.weekly",
                Some(Job {
                    period: Period::Days(7),
                    delay: 10,
                    identifier: Rc::from("cron.weekly"),
                    command: String::from("run-parts --report /etc/cron.weekly"),
                    pid: Cell::new(None),
                    arg_num: 0,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                }),
            ),
            (
                "@monthly	15	cron.monthly	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Monthly,
                    delay: 15,
                    identifier: Rc::from("cron.monthly"),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: Cell::new(None),
                    arg_num: 0,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
        ];

        let job_args: Option<&[&str]> = None;

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, job_args, 0, Some(0)), result);
        }
    }

    #[test]
    fn test_parsejob_args() {
        let jobs_results = [
            (
                "7	10	cron.weekly	run-parts --report /etc/cron.weekly",
                Some(Job {
                    period: Period::Days(7),
                    delay: 10,
                    identifier: Rc::from("cron.weekly"),
                    command: String::from("run-parts --report /etc/cron.weekly"),
                    pid: Cell::new(None),
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                }),
            ),
            (
                "@monthly	15	cron.monthly	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Monthly,
                    delay: 15,
                    identifier: Rc::from("cron.monthly"),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: Cell::new(None),
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
            (
                "@daily	15	custom	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Daily,
                    delay: 15,
                    identifier: Rc::from("custom"),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: Cell::new(None),
                    arg_num: 1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                    file_descriptor: Cell::new(None),
                }),
            ),
        ];

        let job_args: Option<Box<[&str]>> = Some(vec!["other", "custom"].into_boxed_slice());

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, job_args.as_deref(), 0, Some(0)), result);
        }
    }

    #[test]
    fn test_anacrontab() {
        let job_args: Option<&[&str]> = None;

        let tab_result = parse_anacrontab("tests/anacrontab2", job_args);
        assert!(tab_result.is_ok());

        if let Ok((tab2, env_vars, complained)) = tab_result {
            assert_eq!(tab2.max_random_delay, Some(30));
            assert_eq!(tab2.start_hours, Some(6));
            assert_eq!(tab2.start_hours_end, Some(14));
            assert_eq!(tab2.preferred_hour, Some(10));

            assert_eq!(tab2.jobs.len(), 3);

            assert!(!complained);
            if let Some(first_job) = tab2.jobs.first()
                && let Ok(vars) = get_environment_variables_slice(&env_vars, first_job.env_variables_stop_at)
            {
                assert_eq!(vars.first().map(String::as_str), Some("SHELL=/bin/sh"));
                assert_eq!(vars.last().map(String::as_str), Some("TEST_VAR=a"));
            }

            if let Some(third_job) = tab2.jobs.get(2)
                && let Ok(vars) = get_environment_variables_slice(&env_vars, third_job.env_variables_stop_at)
            {
                assert_eq!(vars.last().map(String::as_str), Some("TEST_VAR=b"));
            }
        }
    }

    #[test]
    fn test_wrong_anacrontab() {
        let wrongtab = parse_anacrontab("tests/wrongtab", None);
        assert!(wrongtab.is_ok());

        if let Ok((tab3, _, complained)) = wrongtab {
            assert!(complained);
            assert_eq!(tab3.jobs, [] as [Job; 0]);
        }
    }

    #[test]
    fn test_job_match() {
        for (job_arg, result) in [
            ("cron*", true),
            ("*.daily", true),
            ("cron.*y", true),
            ("cron.daily", true),
            ("", false),
            ("cron.weekly", false),
        ] {
            assert_eq!(job_match(job_arg, "cron.daily"), result);
        }
    }

    #[test]
    fn test_get_environment_variables_slice_out_of_bounds() {
        let env_vars: EnvVars = vec![String::from("SHELL=/bin/sh")].into_boxed_slice();

        let result = get_environment_variables_slice(&env_vars, 5);
        assert!(result.is_err());
    }

    #[test]
    fn test_get_environment_variables_slice_valid() {
        let env_vars: EnvVars = vec![
            String::from("SHELL=/bin/sh"),
            String::from("PATH=/usr/bin"),
            String::from("HOME=/root"),
        ]
        .into_boxed_slice();

        let empty_slice = get_environment_variables_slice(&env_vars, 0);
        assert!(empty_slice.is_ok());
        assert!(empty_slice.is_ok_and(<[String]>::is_empty));

        let partial_slice = get_environment_variables_slice(&env_vars, 2);
        assert!(partial_slice.is_ok_and(|slice| slice.len() == 2));

        let full_slice = get_environment_variables_slice(&env_vars, 3);
        assert!(full_slice.is_ok_and(|slice| slice.len() == 3));
    }

    #[test]
    fn test_parse_env_var_mailto() {
        let mut tab = Anacrontab {
            jobs: Vec::new(),
            max_random_delay: None,
            preferred_hour: None,
            start_hours: None,
            start_hours_end: None,
        };
        // MAILTO is recognized but does not modify any tab fields
        assert!(parse_env_var("MAILTO=", &mut tab));
        assert!(parse_env_var("MAILTO=user@example.com", &mut tab));
        assert_eq!(tab.max_random_delay, None);
    }

    #[test]
    fn test_parse_env_var_unknown_key() {
        let mut tab = Anacrontab {
            jobs: Vec::new(),
            max_random_delay: None,
            preferred_hour: None,
            start_hours: None,
            start_hours_end: None,
        };
        // Unknown keys are accepted as env vars without changing tab fields
        assert!(parse_env_var("SHELL=/bin/sh", &mut tab));
        assert_eq!(tab.max_random_delay, None);
        assert_eq!(tab.preferred_hour, None);

        assert!(parse_env_var("LOGNAME=root", &mut tab));
        assert!(parse_env_var("MY_CUSTOM_VAR=some_value", &mut tab));
    }

    #[test]
    fn test_period_try_from() {
        assert_eq!(Period::from_str("@daily").ok(), Some(Period::Daily));
        assert_eq!(Period::from_str("@weekly").ok(), Some(Period::Weekly));
        assert_eq!(Period::from_str("@monthly").ok(), Some(Period::Monthly));
        assert_eq!(Period::from_str("@yearly").ok(), Some(Period::Yearly));
        assert_eq!(Period::from_str("@annually").ok(), Some(Period::Yearly));
        // backwards-compat misspelling
        assert_eq!(Period::from_str("@annualy").ok(), Some(Period::Yearly));
        assert_eq!(Period::from_str("7").ok(), Some(Period::Days(7)));
        assert_eq!(Period::from_str("0").ok(), Some(Period::Days(0)));
        assert!(Period::from_str("MAX").is_err());
        assert!(Period::from_str("-1").is_err());
        assert!(Period::from_str("@unknown").is_err());
    }
}
