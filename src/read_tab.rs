use std::fs::read_to_string;

use log::warn;

#[derive(Debug)]
pub struct Job {
    pub period: String,
    pub delay: u32,
    pub identifier: String,
    pub command: String,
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
    // TODO: add warn no MAIL support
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
                        tab.preferred_hour = Some(parsed);
                        true
                    } else {
                        false
                    }
                }
                "MAILTO" => { warn!("No support for mailing!"); true},
                "NO_MAIL_OUTPUT" | "MAILFROM" => true,
                _ => false,
            };

            return is_setting;
        }
    }

    false
}

fn parse_job(line: &str) -> Option<Job> {
    let line_fixed = line.replace("  ", "\t").replace("   ", "\t").replace("    ", "\t");

    let mut split_job = line_fixed.split('\t');

    if let Some(period_raw) = split_job.next() {
        if let Some(delay_raw) = split_job.next() {
            if let Some(id_raw) = split_job.next() {
                if let Some(command) = split_job.next() {
                    // TODO: period validation

                    if let Some(delay) = delay_raw.parse().ok() {
                        return Some(Job {
                            period: period_raw.to_string(),
                            delay,
                            identifier: id_raw.to_string(),
                            command: command.to_string(),
                        });
                    }
                }
            }
        }
    }

    None
}

pub fn parse_anacrontab(path: &str) -> Result<Anacrontab, Vec<String>> {
    let input = read_to_string(path).unwrap(); // TODO rm unwrap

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

    let leftovers: Vec<_> = input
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

            Some(line.to_string())
        })
        .collect();

    if !leftovers.is_empty() {
        return Err(leftovers);
    }

    Ok(tab)
}
