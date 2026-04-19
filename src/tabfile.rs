use std::{cmp::Ordering, fs::read_to_string, iter, rc::Rc, sync::OnceLock};

use log::warn;
use nix::unistd::Pid;

use crate::{
    cli::CliArgs,
    error::{CriticalError, ProcessResult},
    scheduling::consider_job,
};

static ENVIRONMENT_VARIABLES: OnceLock<EnvVars> = OnceLock::new();

#[derive(Debug, PartialEq)]
pub enum Period {
    Daily,
    Days(u32),
    Monthly,
    Weekly,
    Yearly,
}

pub struct PeriodParseError;

impl TryFrom<&str> for Period {
    type Error = PeriodParseError;

    fn try_from(str: &str) -> Result<Self, Self::Error> {
        match str {
            "@daily" => Ok(Period::Daily),
            "@weekly" => Ok(Period::Weekly),
            "@monthly" => Ok(Period::Monthly),
            "@yearly" => Ok(Period::Yearly),
            _ => str.parse::<u32>().map(Period::Days).map_err(|_| PeriodParseError),
        }
    }
}

type EnvVars = Vec<String>;

#[derive(Debug, PartialEq)]
pub struct Job {
    pub arg_num: isize,
    pub command: String,
    pub delay: u32,
    pub env_variables_stop_at: usize,
    pub identifier: Rc<String>,
    pub period: Period,
    pub pid: Option<Pid>,
    pub tab_line: usize,
}

#[derive(Debug)]
pub struct Anacrontab {
    pub jobs: Vec<Job>,
    pub preferred_hour: Option<u32>,
    pub random_delay: Option<u32>,
    pub start_hours: Option<u32>,
    pub start_hours_end: Option<u32>,
}

impl Anacrontab {
    #[expect(clippy::unwrap_used, reason = "TODO")]
    #[expect(clippy::unnecessary_wraps, reason = "Can this function error?")]
    pub fn arrange_jobs(&mut self, cli_args: &CliArgs) -> ProcessResult<()> {
        self.jobs.retain(|job| {
            job.arg_num != -1
                && (cli_args.update_only
                    || cli_args.testing_only
                    || consider_job(
                        job,
                        cli_args,
                        self.preferred_hour,
                        self.start_hours,
                        self.start_hours_end,
                    )
                    .unwrap())
        });

        self.sort_jobs(cli_args.now);

        Ok(())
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
    {
        return Some((start, end));
    }

    None
}

fn parse_env_var(line: &str, tab: &mut Anacrontab) -> bool {
    let mut split_env_var = line.split('=');

    if let Some(key) = split_env_var.next()
        && let Some(value) = split_env_var.next()
    {
        match key {
            "RANDOM_DELAY" => {
                if let Ok(parsed) = value.parse() {
                    tab.random_delay = Some(parsed);
                }
            }
            "START_HOURS_RANGE" => {
                if let Some(range) = parse_start_hours(value) {
                    (tab.start_hours, tab.start_hours_end) = (Some(range.0), Some(range.1));
                }
            }
            "PREFERRED_HOUR" => {
                if let Ok(parsed) = value.parse() {
                    // TODO imo this should error if not correctly parsed
                    tab.preferred_hour = Some(parsed);
                }
            }
            "MAILTO" => {
                warn!("anacron: No mailing support in anacron-rs, not mailing output"); // TODO: might need to warn in a different place. 
            }
            _ => (),
        }

        return true;
    }

    false
}

fn parse_job(line: &str, tab_line: usize, job_args: Option<&Vec<&str>>, env_variables_stop_at: usize) -> Option<Job> {
    let mut split_job = line.split_whitespace();

    if let Some(period_raw) = split_job.next()
        && let Some(delay_raw) = split_job.next()
        && let Some(id_raw) = split_job.next()
        && let Some(command) = split_job.next()
        && let Ok(period) = Period::try_from(period_raw)
    {
        let full_command = iter::once(command).chain(split_job).collect::<Vec<_>>().join(" ");

        if let Ok(delay) = delay_raw.parse() {
            let arg_num = job_args
                .as_ref()
                .and_then(|jobs| jobs.iter().position(|i| *i == id_raw))
                .and_then(|x| isize::try_from(x).ok())
                .unwrap_or(-1);

            return Some(Job {
                period,
                delay,
                identifier: Rc::new(id_raw.to_string()),
                command: full_command,
                pid: None,
                arg_num,
                tab_line,
                env_variables_stop_at,
            });
        }
    }

    None
}

pub fn parse_anacrontab(path: &str, job_args: Option<&Vec<&str>>) -> ProcessResult<(Anacrontab, EnvVars)> {
    // read in everything all at once on purpose. No point to use a bufreader
    let input = read_to_string(path).map_err(|_| CriticalError::TabFile(path.to_string()))?;

    let mut tab = Anacrontab {
        random_delay: None,
        start_hours: None,
        start_hours_end: None,
        preferred_hour: None,
        jobs: Vec::new(),
    };

    let mut env_variables: Vec<String> = Vec::with_capacity(10);

    input
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .enumerate()
        .filter_map(|(idx, line)| {
            if let Some(job) = parse_job(line, idx, job_args, env_variables.len()) {
                tab.jobs.push(job);
                return None;
            }
            if parse_env_var(line, &mut tab) {
                env_variables.push(line.to_string());
                return None;
            }

            Some(line)
        })
        .for_each(|parsing_error| {
            warn!("Parsing error: {parsing_error}"); // TODO: better message
        });

    Ok((tab, env_variables))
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

pub fn get_environment_variables(stop_at: usize) -> ProcessResult<&'static [String]> {
    ENVIRONMENT_VARIABLES
        .get()
        .and_then(|all_env_vars| all_env_vars.get(..stop_at))
        .ok_or(CriticalError::EnvVarGetSet)
}

pub fn set_environment_variables(env_vars: EnvVars) -> ProcessResult<()> {
    ENVIRONMENT_VARIABLES
        .set(env_vars)
        .or(ProcessResult::Err(CriticalError::EnvVarGetSet))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // TODO: test sort_jobs

    #[test]
    fn test_parsejob() {
        let jobs_results = [
            (
                "7	10	cron.weekly	run-parts --report /etc/cron.weekly",
                Some(Job {
                    period: Period::Days(7),
                    delay: 10,
                    identifier: Rc::new(String::from("cron.weekly")),
                    command: String::from("run-parts --report /etc/cron.weekly"),
                    pid: None,
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                }),
            ),
            (
                "@monthly	15	cron.monthly	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Monthly,
                    delay: 15,
                    identifier: Rc::new(String::from("cron.monthly")),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: None,
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
        ];

        let job_args: Option<&Vec<&str>> = None;

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, job_args, 0), result);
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
                    identifier: Rc::new(String::from("cron.weekly")),
                    command: String::from("run-parts --report /etc/cron.weekly"),
                    pid: None,
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                }),
            ),
            (
                "@monthly	15	cron.monthly	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Monthly,
                    delay: 15,
                    identifier: Rc::new(String::from("cron.monthly")),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: None,
                    arg_num: -1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
            (
                "@daily	15	custom	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Daily,
                    delay: 15,
                    identifier: Rc::new(String::from("custom")),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: None,
                    arg_num: 1,
                    tab_line: 0,
                    env_variables_stop_at: 0,
                }),
            ),
        ];

        let job_args: Option<&Vec<&str>> = Some(&vec!["other", "custom"]);

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, job_args, 0), result);
        }
    }

    #[test]
    fn test_anacrontab() {
        let job_args: Option<&Vec<&str>> = None;

        let tab_result = parse_anacrontab("tests/anacrontab2", job_args);
        assert!(tab_result.is_ok());

        if let Ok((tab2, env_vars)) = tab_result {
            assert!(set_environment_variables(env_vars).is_ok());
            assert_eq!(tab2.random_delay, Some(30));
            assert_eq!(tab2.start_hours, Some(6));
            assert_eq!(tab2.start_hours_end, Some(14));
            assert_eq!(tab2.preferred_hour, Some(10));

            assert_eq!(tab2.jobs.len(), 3);

            if let Some(first_job) = tab2.jobs.first()
                && let Ok(vars) = get_environment_variables(first_job.env_variables_stop_at)
            {
                assert_eq!(vars.first().map(|s| s.as_str()), Some("SHELL=/bin/sh"));
                assert_eq!(vars.last().map(|s| s.as_str()), Some("TEST_VAR=a"));
            }

            if let Some(third_job) = tab2.jobs.get(2)
                && let Ok(vars) = get_environment_variables(third_job.env_variables_stop_at)
            {
                assert_eq!(vars.last().map(|s| s.as_str()), Some("TEST_VAR=b"));
            }
        };
    }

    #[test]
    fn test_wrong_anacrontab() {
        let job_args: Option<&Vec<&str>> = None;

        let wrongtab = parse_anacrontab("tests/wrongtab", job_args);
        assert!(wrongtab.is_ok());

        if let Ok((tab3, _)) = wrongtab {
            assert!(tab3.jobs.is_empty());
        };
    }
}
