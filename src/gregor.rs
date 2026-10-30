#![allow(
    clippy::arithmetic_side_effects,
    reason = "ops are always bounded depending on the context"
)]

use log::info;
use time::{OffsetDateTime, UtcOffset};

use crate::{
    cli::PROGRAM_NAME_UPPER,
    error::{CriticalError, ProcessResult},
};

const DAYS_IN_MONTH: [i32; 12] = [
    31, // Jan
    28, // Feb (non-leap)
    31, // Mar
    30, // Apr
    31, // May
    30, // Jun
    31, // Jul
    31, // Aug
    30, // Sep
    31, // Oct
    30, // Nov
    31, // Dec
];

#[allow(
    clippy::arbitrary_source_item_ordering,
    reason = "Manual ordering (non-alphabetically), makes more sense."
)]
pub struct Start {
    pub seconds: i64,
    pub day: i32, // gregorian day
    pub year: i32,
    pub month: u32,
    pub day_of_month: u32,
}

impl Start {
    // This is the official start of anacron and is the date that will be set in the spool file
    // after running (NOT the date of when the job finished). The same behavior as the original Anacron.
    pub fn record() -> ProcessResult<Start> {
        let start_dt = local_datetime(OffsetDateTime::now_utc())?;
        let seconds = start_dt.unix_timestamp();

        let (year, month, day_of_month) = (
            start_dt.year(),
            u32::from(u8::from(start_dt.month())),
            u32::from(start_dt.day()),
        );

        let day = day_num(year, month.cast_signed(), day_of_month.cast_signed());

        info!("{PROGRAM_NAME_UPPER} started on {year:04}-{month:02}-{day_of_month:02}");
        Ok(Start {
            seconds,
            day,
            year,
            month,
            day_of_month,
        })
    }
}

fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn local_datetime(utc: OffsetDateTime) -> ProcessResult<OffsetDateTime> {
    let seconds = utc.unix_timestamp();
    let offset = local_offset(utc).ok_or(CriticalError::LocalOffset(seconds))?;
    Ok(utc.to_offset(offset))
}

// 32-bit GNU and older 32-bit musl ABIs expose a 32-bit time_t to the time crate.
// Call their time64 entry point directly rather than narrowing the timestamp.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "32",
    any(target_env = "gnu", target_env = "musl"),
    not(target_arch = "riscv32")
))]
fn local_offset(utc: OffsetDateTime) -> Option<UtcOffset> {
    use std::mem::MaybeUninit;

    unsafe extern "C" {
        fn __localtime64_r(time: *const i64, result: *mut libc::tm) -> *mut libc::tm;
    }

    let seconds = utc.unix_timestamp();
    let mut uninit_tm = MaybeUninit::<libc::tm>::uninit();
    // SAFETY: The pointers are valid, tm is initialized on success, and the
    // single-threaded scheduler cannot concurrently modify the environment.
    let result = unsafe { __localtime64_r(&raw const seconds, uninit_tm.as_mut_ptr()) };
    if result.is_null() {
        return None;
    }
    // SAFETY: A non-null return indicates that tm was initialized.
    let tm = unsafe { uninit_tm.assume_init() };
    UtcOffset::from_whole_seconds(tm.tm_gmtoff).ok()
}

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "32",
    any(target_env = "gnu", target_env = "musl"),
    not(target_arch = "riscv32")
)))]
fn local_offset(utc: OffsetDateTime) -> Option<UtcOffset> {
    UtcOffset::local_offset_at(utc).ok()
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn day_num(year: i32, month: i32, day: i32) -> i32 {
    if !(1..=(i32::MAX / 366)).contains(&year) || !(1..=12).contains(&month) || day < 1 {
        return -1;
    }

    let is_leap = leap(year);
    if month != 2 {
        if day > DAYS_IN_MONTH[(month - 1).cast_unsigned() as usize] {
            return -1;
        }
    } else if (is_leap && day > 29) || (!is_leap && day > 28) {
        return -1;
    }

    let mut dn = (year - 1) * 365 + ((year - 1) / 4) - ((year - 1) / 100) + ((year - 1) / 400);

    for i in 0..(month - 1) {
        dn += DAYS_IN_MONTH[i.cast_unsigned() as usize];
    }

    if month > 2 && is_leap {
        dn += 1;
    }

    dn + day
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn days_last_month(year: i32, month: u32) -> i32 {
    match month {
        1 => DAYS_IN_MONTH[11],
        3 => DAYS_IN_MONTH[1] + i32::from(leap(year)),
        _ => DAYS_IN_MONTH[(month - 2) as usize],
    }
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn days_this_month(year: i32, month: u32) -> i32 {
    match month {
        2 => DAYS_IN_MONTH[1] + i32::from(leap(year)),
        _ => DAYS_IN_MONTH[(month - 1) as usize],
    }
}

pub fn days_last_year(year: i32) -> i32 {
    if leap(year - 1) { 366 } else { 365 }
}

pub fn days_this_year(year: i32) -> i32 {
    if leap(year) { 366 } else { 365 }
}

pub fn get_current_seconds() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn test_leap_year() {
        assert!(leap(2024));
        assert!(!leap(2023));
        assert!(leap(2000));
        assert!(!leap(1900));
    }

    #[test]
    fn test_day_num() {
        assert_eq!(day_num(2024, 1, 1), 738_886);
        assert_eq!(day_num(2024, 2, 29), 738_945);
        assert_eq!(day_num(2023, 2, 28), 738_579);
        assert_eq!(day_num(2023, 13, 1), -1);
        assert_eq!(day_num(2023, 2, 30), -1);
    }

    #[test]
    fn test_future_month_and_year_lengths() {
        assert_eq!(days_last_month(2040, 3), 29);
        assert_eq!(days_this_month(2040, 2), 29);
        assert_eq!(days_last_year(2041), 366);
        assert_eq!(days_this_year(2100), 365);
    }

    #[test]
    fn test_day_num_invalid_inputs() {
        // Year 0 is invalid
        assert_eq!(day_num(0, 1, 1), -1);
        // Month 0 is invalid
        assert_eq!(day_num(2024, 0, 1), -1);
        // Month > 12 is invalid
        assert_eq!(day_num(2024, 13, 1), -1);
        // Day 0 is invalid
        assert_eq!(day_num(2024, 1, 0), -1);
        // Feb 29 in non-leap year is invalid
        assert_eq!(day_num(2023, 2, 29), -1);
        // Feb 30 in leap year is invalid
        assert_eq!(day_num(2024, 2, 30), -1);
        // Day exceeding month length
        assert_eq!(day_num(2024, 4, 31), -1); // April has 30 days
        assert_eq!(day_num(2024, 11, 31), -1); // November has 30 days
    }

    #[test]
    fn test_day_num_month_boundaries() {
        // Jan 31 is valid, Jan 32 is not
        assert!(day_num(2024, 1, 31) > 0);
        assert_eq!(day_num(2024, 1, 32), -1);
        // Feb 29 in leap year 2024 is valid
        assert!(day_num(2024, 2, 29) > 0);
        // Feb 28 in non-leap year is valid
        assert!(day_num(2023, 2, 28) > 0);
        // Dec 31 is valid, Dec 32 is not
        assert!(day_num(2024, 12, 31) > 0);
        assert_eq!(day_num(2024, 12, 32), -1);
    }

    #[test]
    fn test_day_num_sequential_days() {
        // Consecutive days within a month differ by exactly 1
        let day1 = day_num(2024, 1, 1);
        let day2 = day_num(2024, 1, 2);
        assert_eq!(day2 - day1, 1);

        // Jan 31 -> Feb 1 is also 1 day apart
        let jan31 = day_num(2024, 1, 31);
        let feb1 = day_num(2024, 2, 1);
        assert_eq!(feb1 - jan31, 1);

        // Feb 29 -> Mar 1 (leap year) is 1 day apart
        let feb29 = day_num(2024, 2, 29);
        let mar1 = day_num(2024, 3, 1);
        assert_eq!(mar1 - feb29, 1);
    }

    #[test]
    fn test_record_start_date() -> ProcessResult<()> {
        let start = Start::record()?;
        let time_now = SystemTime::now();

        let time_now_secs = time_now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();

        assert!(start.seconds.cast_unsigned() == time_now_secs || start.seconds.cast_unsigned() == time_now_secs + 1);
        Ok(())
    }
}
