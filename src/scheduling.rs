use log::info;

use crate::{
    gregor::get_current_date,
    ops::{open_timestamp_file, update_timestamp_file},
    read_tab::Job,
};

pub fn fake_job(spooldir: &str, ident: &str, year: i32, month: u32, day_of_month: u32) {
    // no locking needed
    let fd = open_timestamp_file(spooldir, ident);
    update_timestamp_file(fd, year, month, day_of_month);
    info!(
        "Updated timestamp for job '{ident}' to {:04}{:02}{:02}",
        year, month, day_of_month
    );
}

pub fn fake_jobs(jobs: &[Job], spooldir: &str) {
    jobs.iter().for_each(|job| {
        // Recalculating the date every time is technically the only right way
        let (year, month, day) = get_current_date();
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
