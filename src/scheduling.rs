use log::info;
use std::time::{Duration, SystemTime};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use signal_hook::consts::signal::*;
use signal_hook::flag;
use std::thread::sleep;
use chrono::{Local, TimeZone};

use crate::{
    gregor::get_current_date,
    ops::{open_timestamp_file, update_timestamp_file},
    read_tab::Job,
    error::ProcessResult,
};

static GOT_SIGALRM: AtomicBool = AtomicBool::new(false);
static GOT_SIGCHLD: AtomicBool = AtomicBool::new(false);
static GOT_SIGUSR1: AtomicBool = AtomicBool::new(false);

pub fn fake_job(spooldir: &str, ident: &str, year: i32, month: u32, day_of_month: u32) {
    // no locking needed
    let fd = open_timestamp_file(spooldir, ident);
    update_timestamp_file(fd, year, month, day_of_month);
    info!(
        "Updated timestamp for job '{ident}' to {:04}{:02}{:02}",
        year, month, day_of_month
    );
}

pub fn fake_jobs(jobs: &[Job], spooldir: &str, start_seconds: u64) {
    jobs.iter().for_each(|job| {
        let now = Local.timestamp_opt(start_seconds as i64, 0).unwrap(); // getting datetime from seconds should never fail
        let (year, month, day) = get_current_date(&now);
        fake_job(spooldir, &job.identifier, year, month, day);
    });
}

pub fn explain_intentations(jobs: &[Job], now: bool, serialize: bool) {

    jobs.iter().for_each(|job| {
        if now {
            info!("Will run job {}", job.identifier);
        } else {
            info!("Will run job `{}' in {} min.", job.identifier, job.delay);
        }
    });

    if serialize {
        info!("Jobs will be executed sequentially");
    }

}

pub fn set_signal_handling() {
    let signals = vec![SIGALRM, SIGCHLD, SIGUSR1];
    for &sig in &signals {
        flag::register(sig, Arc::new(AtomicBool::new(false)))
            .expect("Failed to set signal handler");
    }
}

fn wait_signal() {
    while !GOT_SIGALRM.load(Ordering::Relaxed)
        && !GOT_SIGCHLD.load(Ordering::Relaxed)
        && !GOT_SIGUSR1.load(Ordering::Relaxed)
    {
        sleep(Duration::from_millis(100));
    }
}

pub fn wait_children() {
    // while running_jobs() > 0 {
    //     wait_signal();
    //     if GOT_SIGCHLD.swap(false, Ordering::Relaxed) {
    //         tend_children();
    //     }
    //     if GOT_SIGUSR1.swap(false, Ordering::Relaxed) {
    //         orderly_termination();
    //     }
    // }
}

fn orderly_termination() -> ProcessResult<'static, ()> {
    println!("Received SIGUSR1");
    wait_children();
    println!("Exited");
    Ok(())
}

pub fn xsleep(n: u64) {
    if n == 0 {
        return;
    }
    let start = SystemTime::now();
    while start.elapsed().unwrap().as_secs() < n {
        wait_signal();
        if GOT_SIGCHLD.swap(false, Ordering::Relaxed) {
            tend_children();
        }
        if GOT_SIGUSR1.swap(false, Ordering::Relaxed) {
            orderly_termination();
        }
    }
    GOT_SIGALRM.store(false, Ordering::Relaxed);
}



pub fn time_till(start_sec: u64, delay: u64, now: bool) -> u64 {

    if now {
        return 0
    }

    let job_time = start_sec + delay * 60;

    if job_time <= start_sec {
        return 0;
    }
    job_time - start_sec
}

pub fn launch_job(job: Job) {
    // TODO
}
