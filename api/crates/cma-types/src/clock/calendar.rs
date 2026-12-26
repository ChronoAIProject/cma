//! Gregorian civil dates and whole seconds relative to the Unix epoch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("calendar_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures utc_fields(after_epoch, r)))]
pub fn utc(after_epoch: Option<u64>) -> (i64, u32, u32, u32, u32, u32) {
    let now = after_epoch.unwrap_or(0);
    let (y, m, d) = civil_from_days((now / 86_400) as i64);
    let s = (now % 86_400) as u32;
    (y, m, d, s / 3600, (s % 3600) / 60, s % 60)
}

/// Count days from 0001-01-01. Year zero is a leap year. Handling it
/// explicitly keeps all the divisions on nonnegative numerators.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires 0 <= y <= 600000000000, ensures year_start(y, r)))]
pub fn first_day(y: i64) -> i64 {
    if y == 0 {
        return -366;
    }
    let n = y - 1;
    n * 365 + n / 4 - n / 100 + n / 400
}

/// Zero-based day of year. The thirteenth start is the end of December.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires 0 <= y <= 600000000000, 1 <= m <= 13, ensures month_start(y, m, r)))]
pub fn offset(y: i64, m: u32) -> i64 {
    // Count February as 30 days, then remove the extra day or two.
    let base = (367 * i64::from(m) - 362) / 12;
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    if m <= 2 {
        base
    } else if leap {
        base - 1
    } else {
        base - 2
    }
}

/// The average year in a 400-year cycle gives an estimate within one
/// year of the date. Use actual year starts to resolve the boundaries.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires 0 <= z <= 213503982334601, ensures civil_date(z as int, r)))]
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let day = z + 719_162;
    let estimate = day * 400 / 146_097 + 1;
    let year = if day < first_day(estimate) {
        estimate - 1
    } else if day >= first_day(estimate + 1) {
        estimate + 1
    } else {
        estimate
    };
    let ordinal = day - first_day(year);
    let mut m = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant in_year(z, year, ordinal, m), decreases 13 - m))]
    while m < 12 && ordinal >= offset(year, m + 1) {
        m += 1;
    }
    (year, m, (ordinal - offset(year, m) + 1) as u32)
}

/// A provisional day may spill past the end of the month.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires 0 <= y <= 9999, 1 <= m <= 12, 1 <= d <= 99, ensures day_number(y, m, d, r)))]
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    first_day(y) - 719_162 + offset(y, m) + i64::from(d) - 1
}

/// Only the two- and four-digit timestamp fields use this decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires bytes.len() <= 4, ensures decimal(bytes@, r)))]
pub fn digits(bytes: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= bytes.len() <= 4, decimal(bytes@.subrange(0, i as int), Some(value)), decreases bytes.len() - i))]
    while i < bytes.len() {
        let b = bytes[i];
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(b - b'0');
        i += 1;
    }
    Some(value)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures timestamp(bytes@, r)))]
pub fn parse_utc(bytes: &[u8]) -> Option<u64> {
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return None;
    }
    let year = i64::from(digits(&bytes[0..4])?);
    let month = digits(&bytes[5..7])?;
    let day = digits(&bytes[8..10])?;
    let hour = digits(&bytes[11..13])?;
    let minute = digits(&bytes[14..16])?;
    let second = digits(&bytes[17..19])?;
    if year < 1970
        || !(1..=12).contains(&month)
        || day == 0
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    if i64::from(day) > offset(year, month + 1) - offset(year, month) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days as u64 * 86_400 + u64::from(hour * 3600 + minute * 60 + second))
}
