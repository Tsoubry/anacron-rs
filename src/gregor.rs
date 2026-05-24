#![allow(
    clippy::arithmetic_side_effects,
    reason = "ops are always bounded depending on the context"
)]

use std::sync::OnceLock;

use chrono::{DateTime, Datelike as _, Local};
use log::debug;

// TODO: do all of these still need to be global statics?
static START: OnceLock<DateTime<Local>> = OnceLock::new();
static START_SECONDS: OnceLock<i64> = OnceLock::new();
static START_DAY: OnceLock<i32> = OnceLock::new();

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

fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn day_num(ymd: (i32, i32, i32)) -> i32 {
    let (year, month, day) = ymd;

    if !(1..=(i32::MAX / 366)).contains(&year) || !(1..=12).contains(&month) || day < 1 {
        return -1;
    }

    let isleap = leap(year);
    if month != 2 {
        if day > DAYS_IN_MONTH[(month - 1).cast_unsigned() as usize] {
            return -1;
        }
    } else if (isleap && day > 29) || (!isleap && day > 28) {
        return -1;
    }

    let mut dn = (year - 1) * 365 + ((year - 1) / 4) - ((year - 1) / 100) + ((year - 1) / 400);

    for i in 0..(month - 1) {
        dn += DAYS_IN_MONTH[i.cast_unsigned() as usize];
    }

    if month > 2 && isleap {
        dn += 1;
    }

    dn + day
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn days_last_month() -> i32 {
    let now = Local::now();
    let year = now.year();
    let month = now.month().cast_signed();

    match month {
        1 => DAYS_IN_MONTH[11],
        3 => DAYS_IN_MONTH[1] + i32::from(leap(year)),
        _ => DAYS_IN_MONTH[(month - 2).cast_unsigned() as usize],
    }
}

#[allow(clippy::indexing_slicing, reason = "Month is always bounded between 1 and 12")]
pub fn days_this_month() -> i32 {
    let now = Local::now();
    let year = now.year();
    let month = now.month().cast_signed();

    match month {
        2 => DAYS_IN_MONTH[1] + i32::from(leap(year)),
        _ => DAYS_IN_MONTH[(month - 1).cast_unsigned() as usize],
    }
}

pub fn days_last_year() -> i32 {
    let now = Local::now();
    let year = now.year();

    if leap(year - 1) { 366 } else { 365 }
}

pub fn days_this_year() -> i32 {
    let now = Local::now();
    let year = now.year();

    if leap(year) { 366 } else { 365 }
}

pub fn get_current_seconds() -> i64 {
    let now: DateTime<Local> = Local::now();
    now.timestamp()
}

#[allow(
    clippy::expect_used,
    reason = "Failure to access static oncelocks should never happen, otherwise there's a logic error in the app."
)]
// This is not only the official start of anacron, but will also decide what date will be set in the spool file after
// running (NOT the date of when the job finished). The same behavior as the original Anacron.
pub fn record_start_date() -> (i32, u32, u32) {
    let now: DateTime<Local> = Local::now();
    let now_seconds = now.timestamp();

    #[allow(
        clippy::cast_possible_truncation,
        reason = "safe to downcast, rounding down is supposed to happen"
    )]
    let now_days = day_num((now.year(), now.month().cast_signed(), now.day().cast_signed()));

    START.set(now).expect("Can't set datetime, this should never happen!");

    START_SECONDS
        .set(now_seconds)
        .expect("Can't set seconds, this should never happen!");

    START_DAY
        .set(now_days)
        .expect("Can't set days, this should never happen!");

    let (year, month, day) = get_start_date();
    debug!("Anacron started on {year:04}-{month:02}-{day:02}");
    (year, month, day)
}

#[allow(
    clippy::expect_used,
    reason = "Failure to access static oncelocks should never happen, otherwise there's a logic error in the app."
)]
pub fn get_start_seconds<'secs>() -> &'secs i64 {
    START_SECONDS
        .get()
        .expect("Can't get seconds, this should never happen!")
}

#[allow(
    clippy::expect_used,
    reason = "Failure to access static oncelocks should never happen, otherwise there's a logic error in the app."
)]
pub fn get_start_day<'days>() -> &'days i32 {
    START_DAY.get().expect("Can't get start day, this should never happen!")
}

#[allow(
    clippy::expect_used,
    reason = "Failure to access static oncelocks should never happen, otherwise there's a logic error in the app."
)]
pub fn get_start_date() -> (i32, u32, u32) {
    let date = START.get().expect("Can't get start date, this should never happen!");
    (date.year(), date.month(), date.day())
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
        assert_eq!(day_num((2024, 1, 1)), 738886);
        assert_eq!(day_num((2024, 2, 29)), 738945);
        assert_eq!(day_num((2023, 2, 28)), 738579);
        assert_eq!(day_num((2023, 13, 1)), -1);
        assert_eq!(day_num((2023, 2, 30)), -1);
    }

    #[test]
    fn test_function_panics() {
        for function in [days_last_month, days_this_month, days_last_year, days_this_year] {
            let result = std::panic::catch_unwind(|| function());
            assert!(result.is_ok());
        }
    }

    #[test]
    fn test_record_start_date() {
        let _ = record_start_date();
        let time_now = SystemTime::now();

        let time_now_secs = time_now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let start_secs = *START_SECONDS
            .get()
            .expect("Can't get seconds, this should never happen!");

        assert!(start_secs as u64 == time_now_secs || start_secs as u64 == time_now_secs + 1);
    }
}
