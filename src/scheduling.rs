use crate::{gregor::get_current_date, ops::fake_job, read_tab::Job};

pub fn fake_jobs(jobs: &Vec<Job>, spooldir: &str) {
    jobs.iter().for_each(|job| {
        // Recalculating the date every time is technically the only right way
        let (year, month, day) = get_current_date();
        fake_job(spooldir, &job.identifier, year, month, day);
    });
}
