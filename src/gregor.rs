use chrono::{Datelike, Local};

const DAYS_IN_MONTH: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

pub fn day_num(year: i32, month: i32, day: i32) -> Option<i32> {
    if year < 1 || !(1..=12).contains(&month) || day < 1 {
        return None;
    }

    let leap = is_leap(year);
    let max_day = if month == 2 && leap {
        29
    } else {
        DAYS_IN_MONTH[(month - 1) as usize]
    };

    if day > max_day {
        return None;
    }

    let i = year - 1;
    let mut dn = (i * 365) + ((i / 4) - (i / 100) + (i / 400));

    for m in 1..month {
        dn += DAYS_IN_MONTH[(m - 1) as usize];
    }

    if month > 2 && leap {
        dn += 1;
    }

    dn += day;
    Some(dn)
}

pub fn days_last_month() -> i32 {
    let now = Local::now();
    match now.month() {
        1 => DAYS_IN_MONTH[11],
        3 => DAYS_IN_MONTH[1] + i32::from(is_leap(now.year())),
        m => DAYS_IN_MONTH[(m - 2) as usize],
    }
}

pub fn days_this_month() -> i32 {
    let now = Local::now();
    match now.month() {
        2 => DAYS_IN_MONTH[1] + i32::from(is_leap(now.year())),
        m => DAYS_IN_MONTH[(m - 1) as usize],
    }
}

pub fn days_last_year() -> i32 {
    if is_leap(Local::now().year() - 1) {
        366
    } else {
        365
    }
}

pub fn days_this_year() -> i32 {
    if is_leap(Local::now().year()) {
        366
    } else {
        365
    }
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}
