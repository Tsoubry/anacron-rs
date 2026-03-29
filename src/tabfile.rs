use std::{cmp::Ordering, fs::read_to_string, rc::Rc};

use log::warn;
use nix::unistd::Pid;

use crate::{
    cli::CliArgs,
    error::{CriticalError, ProcessResult},
    scheduling::consider_job,
};

#[derive(Debug, PartialEq)]
pub enum Period {
    Days(u32),
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

pub struct PeriodParseError;

impl TryFrom<&str> for Period {
    type Error = PeriodParseError;

    fn try_from(s: &str) -> Result<Self, Self::Error> {
        match s {
            "@daily" => Ok(Period::Daily),
            "@weekly" => Ok(Period::Weekly),
            "@monthly" => Ok(Period::Monthly),
            "@yearly" => Ok(Period::Yearly),
            // TODO: Unknown named period
            _ => s.parse::<u32>().map(Period::Days).map_err(|_| PeriodParseError),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Job {
    pub period: Period,
    pub delay: u32,
    pub identifier: Rc<String>,
    pub command: String,
    pub pid: Option<Pid>,
    pub arg_num: isize,
    pub tab_line: usize,
    pub env_variables: Vec<Rc<String>>,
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

    return job1.tab_line.cmp(&job2.tab_line);
}

#[derive(Debug)]
pub struct Anacrontab {
    pub shell: Option<String>,
    pub path: Option<String>,
    pub home: Option<String>,
    pub logname: Option<String>,
    pub random_delay: Option<u32>,
    pub start_hours: Option<u32>,
    pub start_hours_end: Option<u32>,
    pub preferred_hour: Option<u32>,
    pub jobs: Vec<Job>,
}

impl Anacrontab {
    pub fn arrange_jobs(&mut self, cli_args: &CliArgs) -> ProcessResult<()> {
        self.jobs.retain(|job| {
            job.arg_num != -1
                && (cli_args.update_only
                    || cli_args.testing_only
                    || consider_job(
                        &job,
                        cli_args,
                        &self.preferred_hour,
                        &self.start_hours,
                        &self.start_hours_end,
                    )
                    .unwrap()) // TODO: fix this unwrap!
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

    if let Some(start) = splitted.next().and_then(|s| s.parse().ok()) {
        if let Some(end) = splitted.next().and_then(|s| s.parse().ok()) {
            return Some((start, end));
        };
    };

    None
}

fn parse_env_var(line: &str, tab: &mut Anacrontab) -> bool {
    let mut split_env_var = line.split('=');

    if let Some(key) = split_env_var.next() {
        if let Some(value) = split_env_var.next() {
            match key {
                "SHELL" => {
                    tab.shell = Some(value.to_string());
                }
                "PATH" => {
                    tab.path = Some(value.to_string());
                }
                "HOME" => {
                    tab.home = Some(value.to_string());
                }
                "LOGNAME" => {
                    tab.logname = Some(value.to_string());
                }
                "RANDOM_DELAY" => {
                    if let Ok(parsed) = value.parse() {
                        tab.random_delay = Some(parsed);
                    }
                }
                "START_HOURS_RANGE" => {
                    if let Some(range) = parse_start_hours(value) {
                        (tab.start_hours, tab.start_hours_end) = (Some(range.0), Some(range.1));
                    };
                }
                "PREFERRED_HOUR" => {
                    if let Ok(parsed) = value.parse() {
                        // TODO imo this should error if not correctly parsed
                        tab.preferred_hour = Some(parsed);
                    }
                }
                "MAILTO" => {
                    warn!("No support for mailing!");
                }
                _ => (),
            };

            return true;
        }
    }

    false
}

fn parse_job(line: &str, tab_line: usize, job_args: &Option<Vec<&str>>, env_variables: Vec<Rc<String>>) -> Option<Job> {
    let mut split_job = line.split_whitespace();

    if let Some(period_raw) = split_job.next() {
        if let Some(delay_raw) = split_job.next() {
            if let Some(id_raw) = split_job.next() {
                if let Some(command) = split_job.next() {
                    if let Ok(period) = Period::try_from(period_raw) {
                        let full_command = std::iter::once(command).chain(split_job).collect::<Vec<_>>().join(" ");

                        if let Ok(delay) = delay_raw.parse() {
                            let arg_num = job_args
                                .as_ref()
                                .map(|jobs| jobs.iter().position(|i| *i == id_raw))
                                .flatten()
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
                                env_variables,
                            });
                        }
                    }
                }
            }
        }
    }

    None
}

pub fn parse_anacrontab(path: &str, job_args: &Option<Vec<&str>>) -> ProcessResult<Anacrontab> {
    // read in everything all at once on purpose. No point to use a bufreader
    let input = read_to_string(path).map_err(|_| CriticalError::TabFileError(path.to_string()))?;

    let mut tab = Anacrontab {
        shell: None,
        path: None,
        home: None,
        logname: None,
        random_delay: None,
        start_hours: None,
        start_hours_end: None,
        preferred_hour: None,
        jobs: Vec::new(),
    };

    let mut env_variables: Vec<Rc<String>> = Vec::with_capacity(10);

    input
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .enumerate()
        .filter_map(|(idx, line)| {
            if let Some(job) = parse_job(line, idx, job_args, env_variables.clone()) {
                tab.jobs.push(job);
                return None;
            } else {
                if parse_env_var(line, &mut tab) {
                    env_variables.push(Rc::new(line.to_string()));
                    return None;
                }
            };

            Some(line)
        })
        .for_each(|parsing_error| {
            warn!("Parsing error: {parsing_error}"); // TODO: better message
        });

    Ok(tab)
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
                    env_variables: vec![],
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
                    env_variables: vec![],
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
        ];

        let job_args: Option<Vec<&str>> = None;

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, &job_args, vec![]), result);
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
                    env_variables: vec![],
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
                    env_variables: vec![],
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
                    env_variables: vec![],
                }),
            ),
        ];

        let job_args: Option<Vec<&str>> = Some(vec!["other", "custom"]);

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job, 0, &job_args, vec![]), result);
        }
    }

    #[test]
    fn test_anacrontab() {
        let job_args: Option<Vec<&str>> = None;

        let anacrontab2 = parse_anacrontab("anacrontab2", &job_args);
        assert!(anacrontab2.is_ok());

        if let Ok(tab2) = anacrontab2 {
            assert_eq!(tab2.shell, Some(String::from("/bin/sh")));
            assert_eq!(
                tab2.path,
                Some(String::from(
                    "/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin"
                ))
            );
            assert_eq!(tab2.home, Some(String::from("/root")));
            assert_eq!(tab2.logname, Some(String::from("root")));
            assert_eq!(tab2.random_delay, Some(30));
            assert_eq!(tab2.start_hours, Some(6));
            assert_eq!(tab2.start_hours_end, Some(14));
            assert_eq!(tab2.preferred_hour, Some(10));

            assert_eq!(tab2.jobs.len(), 3);

            if let Some(first_job) = tab2.jobs.first() {
                assert_eq!(
                    first_job.env_variables.first().map(|s| s.as_str()),
                    Some("SHELL=/bin/sh")
                );
                // assert_eq!(first_job.env_variables.last().map(|s|s.as_str()), Some("TEST_VAR=a"));
            }

            if let Some(third_job) = tab2.jobs.get(2) {
                assert_eq!(third_job.env_variables.last().map(|s| s.as_str()), Some("TEST_VAR=b"));
            }
        };

        let wrongtab = parse_anacrontab("wrongtab", &job_args);
        assert!(wrongtab.is_ok());

        if let Ok(tab3) = wrongtab {
            assert!(tab3.jobs.is_empty());
        };
    }
}
