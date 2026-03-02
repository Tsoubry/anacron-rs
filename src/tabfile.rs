use std::fs::read_to_string;

use log::warn;
use nix::unistd::Pid;

use crate::error::{CriticalError, ProcessResult};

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
            _ => s.parse::<u32>().map(Period::Days).map_err(|_| PeriodParseError),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Job {
    pub period: Period,
    pub delay: u32,
    pub identifier: String,
    pub command: String,
    pub pid: Option<Pid>,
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

fn parse_start_hours(line: &str) -> Option<(u32, u32)> {
    let mut splitted = line.split('-');

    if let Some(start) = splitted.next().and_then(|s| s.parse().ok()) {
        if let Some(end) = splitted.next().and_then(|s| s.parse().ok()) {
            return Some((start, end));
        };
    };

    None
}

fn parse_setting(line: &str, tab: &mut Anacrontab) -> bool {
    let mut split_setting = line.split('=');

    if let Some(key) = split_setting.next() {
        if let Some(value) = split_setting.next() {
            let is_setting = match key {
                "SHELL" => {
                    tab.shell = Some(value.to_string());
                    true
                }
                "PATH" => {
                    tab.path = Some(value.to_string());
                    true
                }
                "HOME" => {
                    tab.home = Some(value.to_string());
                    true
                }
                "LOGNAME" => {
                    tab.logname = Some(value.to_string());
                    true
                }
                "RANDOM_DELAY" => {
                    if let Ok(parsed) = value.parse() {
                        tab.random_delay = Some(parsed);
                        true
                    } else {
                        false
                    }
                }
                "START_HOURS_RANGE" => {
                    if let Some(range) = parse_start_hours(value) {
                        (tab.start_hours, tab.start_hours_end) = (Some(range.0), Some(range.1));
                        return true;
                    };

                    false
                }
                "PREFERRED_HOUR" => {
                    if let Ok(parsed) = value.parse() {
                        // TODO imo this should error if not correctly parsed
                        tab.preferred_hour = Some(parsed);
                        true
                    } else {
                        false
                    }
                }
                "MAILTO" => {
                    warn!("No support for mailing!");
                    true
                }
                "NO_MAIL_OUTPUT" | "MAILFROM" => true,
                _ => false,
            };

            return is_setting;
        }
    }

    false
}

fn parse_job(line: &str) -> Option<Job> {
    let mut split_job = line.split_whitespace();

    if let Some(period_raw) = split_job.next() {
        if let Some(delay_raw) = split_job.next() {
            if let Some(id_raw) = split_job.next() {
                if let Some(command) = split_job.next() {
                    if let Ok(period) = Period::try_from(period_raw) {
                        let full_command = std::iter::once(command).chain(split_job).collect::<Vec<_>>().join(" ");

                        if let Ok(delay) = delay_raw.parse() {
                            return Some(Job {
                                period,
                                delay,
                                identifier: id_raw.to_string(),
                                command: full_command,
                                pid: None,
                            });
                        }
                    }
                }
            }
        }
    }

    None
}

pub fn parse_anacrontab<'a>(path: &'a str) -> ProcessResult<'a, Anacrontab> {
    // read in everything all at once on purpose. No point to use a bufreader
    let input = read_to_string(path).map_err(|_| CriticalError::TabFileError(path))?;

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

    input
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .filter_map(|line| {
            if let Some(job) = parse_job(line) {
                tab.jobs.push(job);
                return None;
            } else {
                if parse_setting(line, &mut tab) {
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

    #[test]
    fn test_parsejob() {
        let jobs_results = [
            (
                "7	10	cron.weekly	run-parts --report /etc/cron.weekly",
                Some(Job {
                    period: Period::Days(7),
                    delay: 10,
                    identifier: String::from("cron.weekly"),
                    command: String::from("run-parts --report /etc/cron.weekly"),
                    pid: None,
                }),
            ),
            (
                "@monthly	15	cron.monthly	run-parts --report /etc/cron.monthly",
                Some(Job {
                    period: Period::Monthly,
                    delay: 15,
                    identifier: String::from("cron.monthly"),
                    command: String::from("run-parts --report /etc/cron.monthly"),
                    pid: None,
                }),
            ),
            ("MAX	5	cron.daily	run-parts --report /etc/cron.daily", None),
        ];

        for (raw_job, result) in jobs_results {
            assert_eq!(parse_job(raw_job), result);
        }
    }

    #[test]
    fn test_anacrontab() {
        let anacrontab2 = parse_anacrontab("anacrontab2");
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
        };

        let wrongtab = parse_anacrontab("wrongtab");
        assert!(wrongtab.is_ok());

        if let Ok(tab3) = wrongtab {
            assert!(tab3.jobs.is_empty());
        };
    }
}
