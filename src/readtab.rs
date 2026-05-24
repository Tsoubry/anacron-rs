use std::cmp::Ordering;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use glob::Pattern;
use rand::Rng;
use regex::Regex;

use crate::global::{EnvRec, JobRec, State};
use crate::lock::consider_job;

pub fn read_tab(state: &mut State, cwd: &Path) -> Result<()> {
    let tab_path = if Path::new(&state.opts.anacrontab).is_absolute() {
        Path::new(&state.opts.anacrontab).to_path_buf()
    } else {
        cwd.join(&state.opts.anacrontab)
    };

    let content = fs::read_to_string(&tab_path)
        .with_context(|| format!("Error opening {}", state.opts.anacrontab))?;

    let parser = Parser::new()?;
    for (line_no, line) in read_tab_lines(&content).iter().enumerate() {
        parse_line(state, &parser, line_no as i32 + 1, line);
    }

    Ok(())
}

pub fn arrange_jobs(state: &mut State) -> Result<()> {
    state.arranged_jobs.clear();

    for idx in 0..state.jobs.len() {
        if state.jobs[idx].arg_num == -1 {
            continue;
        }

        if state.opts.update_only || state.opts.testing_only || consider_job(state, idx)? {
            state.arranged_jobs.push(idx);
        }
    }

    let now = state.opts.now;
    let jobs = &state.jobs;
    state
        .arranged_jobs
        .sort_by(|a, b| execution_order(jobs, now, *a, *b));
    Ok(())
}

fn execution_order(jobs: &[JobRec], now: bool, a: usize, b: usize) -> Ordering {
    let ja = &jobs[a];
    let jb = &jobs[b];

    if now {
        let d = ja.arg_num - jb.arg_num;
        if d != 0 {
            return d.cmp(&0);
        }
    }

    let d = ja.delay - jb.delay;
    if d != 0 {
        return d.cmp(&0);
    }

    (ja.tab_line - jb.tab_line).cmp(&0)
}

fn parse_line(state: &mut State, parser: &Parser, line_no: i32, line: &str) {
    if parser.empty.is_match(line) {
        return;
    }

    if let Some(caps) = parser.env.captures(line) {
        let env_var = caps.get(1).map_or("", |m| m.as_str());
        let value = caps.get(2).map_or("", |m| m.as_str());
        parse_env_assignment(state, parser, line_no, env_var, value);
        state.envs.push(EnvRec {
            assign: format!("{env_var}={value}"),
        });
        return;
    }

    if let Some(caps) = parser.job.captures(line) {
        let period = parse_num(caps.get(1).map_or("", |m| m.as_str()));
        let delay = parse_num(caps.get(2).map_or("", |m| m.as_str()));
        let ident = caps.get(3).map_or("", |m| m.as_str());
        let command = caps.get(4).map_or("", |m| m.as_str());

        if period.is_none() || delay.is_none() {
            state.logger.complain(&format!(
                "{}: number out of range on line {}, skipping",
                state.opts.anacrontab, line_no
            ));
            return;
        }

        state.jobs.push(JobRec {
            period: period.unwrap_or_default(),
            named_period: 0,
            delay: delay.unwrap_or_default().saturating_add(state.random_delay),
            ident: ident.to_string(),
            command: command.to_string(),
            tab_line: line_no,
            arg_num: job_arg_num(&state.opts.job_args, ident),
            prev_env_idx: state.envs.len().checked_sub(1),
            timestamp_file: None,
            job_pid: None,
        });
        return;
    }

    if let Some(caps) = parser.pjob.captures(line) {
        let period_name = caps.get(1).map_or("", |m| m.as_str());
        let delay = parse_num(caps.get(2).map_or("", |m| m.as_str()));
        let ident = caps.get(3).map_or("", |m| m.as_str());
        let command = caps.get(4).map_or("", |m| m.as_str());

        let named_period = match period_name {
            "@monthly" => 1,
            "@yearly" | "@annually" | "@annualy" => 2,
            "@daily" => 3,
            "@weekly" => 4,
            _ => {
                state.logger.complain(&format!(
                    "{}: Unknown named period on line {}, skipping",
                    state.opts.anacrontab, line_no
                ));
                return;
            }
        };

        if delay.is_none() {
            state.logger.complain(&format!(
                "{}: number out of range on line {}, skipping",
                state.opts.anacrontab, line_no
            ));
            return;
        }

        state.jobs.push(JobRec {
            period: 0,
            named_period,
            delay: delay.unwrap_or_default().saturating_add(state.random_delay),
            ident: ident.to_string(),
            command: command.to_string(),
            tab_line: line_no,
            arg_num: job_arg_num(&state.opts.job_args, ident),
            prev_env_idx: state.envs.len().checked_sub(1),
            timestamp_file: None,
            job_pid: None,
        });
        return;
    }

    state.logger.complain(&format!(
        "Invalid syntax in {} on line {} - skipping this line",
        state.opts.anacrontab, line_no
    ));
}

fn parse_env_assignment(
    state: &mut State,
    parser: &Parser,
    line_no: i32,
    env_var: &str,
    value: &str,
) {
    if env_var == "START_HOURS_RANGE" {
        if let Some(caps) = parser.range.captures(value) {
            let from = parse_num(caps.get(1).map_or("", |m| m.as_str())).unwrap_or_default();
            let to = parse_num(caps.get(2).map_or("", |m| m.as_str())).unwrap_or_default();
            if to >= from {
                state.range_start = from;
                state.range_stop = to;
            } else {
                state.range_start = 0;
                state.range_stop = 0;
                state.logger.complain(&format!(
                    "Invalid syntax in {} on line {} - skipping this line",
                    state.opts.anacrontab, line_no
                ));
            }
        }
    } else if env_var == "RANDOM_DELAY" {
        if let Some(caps) = parser.integer.captures(value)
            && let Some(max) = parse_num(caps.get(1).map_or("", |m| m.as_str()))
        {
            let mut rng = rand::rng();
            state.random_delay = rng.random_range(0..=max.max(0));
        }
    } else if env_var == "PREFERRED_HOUR"
        && let Some(caps) = parser.integer.captures(value)
        && let Some(hour) = parse_num(caps.get(1).map_or("", |m| m.as_str()))
    {
        if (0..=24).contains(&hour) {
            state.preferred_hour = hour;
        } else {
            state.preferred_hour = -1;
            state.logger.complain(&format!(
                "Invalid syntax in {} on line {} - skipping this line",
                state.opts.anacrontab, line_no
            ));
        }
    }
}

fn parse_num(input: &str) -> Option<i32> {
    input
        .parse::<i64>()
        .ok()
        .and_then(|v| i32::try_from(v).ok())
}

fn job_arg_num(job_args: &[String], ident: &str) -> i32 {
    for (idx, arg) in job_args.iter().enumerate() {
        if Pattern::new(arg).is_ok_and(|pat| pat.matches(ident)) {
            return idx as i32;
        }
    }
    -1
}

fn read_tab_lines(content: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut prev = None;

    for c in content.chars() {
        if c == '\n' && prev != Some('\\') {
            if let Some(p) = prev.take() {
                current.push(p);
            }
            lines.push(std::mem::take(&mut current));
            continue;
        }

        if !(prev == Some('\\') && c == '\n')
            && let Some(p) = prev.take()
        {
            if p == '\n' {
                current.push(' ');
            } else {
                current.push(p);
            }
        }

        prev = Some(c);
    }

    if let Some(p) = prev {
        current.push(p);
    }

    if !current.is_empty() {
        lines.push(current);
    }

    lines
}

struct Parser {
    empty: Regex,
    env: Regex,
    job: Regex,
    pjob: Regex,
    range: Regex,
    integer: Regex,
}

impl Parser {
    fn new() -> Result<Self> {
        Ok(Self {
            empty: Regex::new(r"^[ \t]*($|#)")?,
            env: Regex::new(r"^[ \t]*([^ \t=]+)[ \t]*=(.*)$")?,
            job: Regex::new(
                r"^[ \t]*([[:digit:]]+)[ \t]+([[:digit:]]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$",
            )?,
            pjob: Regex::new(
                r"^[ \t]*(@[^ \t]+)[ \t]+([[:digit:]]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$",
            )?,
            range: Regex::new(r"^([[:digit:]]+)-([[:digit:]]+)$")?,
            integer: Regex::new(r"^([[:digit:]]+)$")?,
        })
    }
}
