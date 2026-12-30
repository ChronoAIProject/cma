//! Query decisions on measured text and nanoseconds since the Unix epoch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("filters_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Bound<'a> {
    Missing,
    Invalid,
    Parsed(i128, &'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TimeError {
    Format,
    Order,
}

pub type Bounds = Result<(Option<i64>, Option<i64>), TimeError>;

/// The time parser truncates at nine digits. Preserve the remaining
/// fraction (including leading zeroes) until after exact ordering.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures parsed_bound(ns, stamp@, r)))]
pub fn bound(ns: Option<i128>, stamp: &[u8]) -> Bound<'_> {
    let Some(nanos) = ns else {
        return Bound::Invalid;
    };
    let mut dot = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant dot <= stamp.len(), forall|i:int| 0 <= i < dot ==> stamp@[i] != 46, decreases stamp.len() - dot))]
    while dot < stamp.len() && stamp[dot] != b'.' {
        dot += 1;
    }
    if stamp.len() - dot <= 10 {
        return Bound::Parsed(nanos, &stamp[..0]);
    }
    let start = dot + 10;
    let mut zone = dot + 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant first_dot(stamp@, dot as int), start == dot + 10, start < stamp.len(), dot < zone <= stamp.len(), forall|i:int| dot < i < zone ==> !marker(#[trigger] stamp@[i]), decreases stamp.len() - zone))]
    while zone < stamp.len() && !matches!(stamp[zone], b'Z' | b'z' | b'+' | b'-') {
        zone += 1;
    }
    if zone <= start {
        return Bound::Parsed(nanos, &stamp[..0]);
    }
    let mut end = zone;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant first_dot(stamp@, dot as int), start == dot + 10, start <= end <= zone <= stamp.len(), first_zone(stamp@, dot as int, zone as int), forall|i:int| end <= i < zone ==> stamp@[i] == 48, decreases end - start))]
    while end > start && stamp[end - 1] == b'0' {
        end -= 1;
    }
    Bound::Parsed(nanos, &stamp[start..end])
}

/// Rust division rounds toward zero. Only positive remainders need an
/// increment for the ceiling, even at the extremes of i128.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures ceiling(nanos, r)))]
pub fn ceil_ms(nanos: i128) -> i128 {
    nanos / 1_000_000 + if nanos % 1_000_000 > 0 { 1 } else { 0 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures earlier_tail(a@, b@, r)))]
pub fn tail_lt(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= a.len(), i <= b.len(), forall|j:int| 0 <= j < i ==> a@[j] == b@[j], decreases a.len() - i))]
    while i < a.len() && i < b.len() {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
        i += 1;
    }
    a.len() < b.len()
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures milliseconds(b, r)))]
pub fn to_millis(b: Bound<'_>) -> Result<Option<i64>, TimeError> {
    match b {
        Bound::Missing => Ok(None),
        Bound::Invalid => Err(TimeError::Format),
        Bound::Parsed(n, tail) => {
            let mut ms = ceil_ms(n);
            if !tail.is_empty() && n % 1_000_000 == 0 {
                ms += 1;
            }
            if ms < i128::from(i64::MIN) || ms > i128::from(i64::MAX) {
                Err(TimeError::Format)
            } else {
                Ok(Some(ms as i64))
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures ordered_bounds(from, before, r)))]
pub fn bounds(from: Bound<'_>, before: Bound<'_>) -> Bounds {
    if let (Bound::Parsed(x, a), Bound::Parsed(y, b)) = (from, before) {
        if x > y || (x == y && !tail_lt(a, b)) {
            return Err(TimeError::Order);
        }
    }
    Ok((to_millis(from)?, to_millis(before)?))
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures whole_days(sec, nano, r)))]
pub fn days_policy(sec: u64, nano: u32) -> Option<u32> {
    let days = sec / 86_400;
    if nano == 0 && days != 0 && days <= u64::from(u32::MAX) && days * 86_400 == sec {
        Some(days as u32)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained(days, cutoff_ns, bounds, r)))]
pub fn retention(
    days: Option<u32>,
    cutoff_ns: Option<i128>,
    bounds: Bounds,
) -> Option<(u32, bool)> {
    let days = days?;
    let cutoff = ceil_ms(cutoff_ns?);
    let Ok((from, before)) = bounds else {
        return None;
    };
    let older = matches!(from, Some(start) if i128::from(start) < cutoff)
        || matches!(before, Some(end) if i128::from(end) <= cutoff);
    Some((days, older))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Text {
    pub bytes: usize,
    pub trimmed: bool,
    pub control: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueryError {
    Actor,
    Limit,
    Cursor,
    Time(TimeError),
}

/// The prefix is an optionally signed decimal i64. After the first colon
/// the identifier can contain any bytes, including more colons.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures valid_cursor(bytes@, r)))]
pub fn cursor_ok(bytes: &[u8]) -> bool {
    if bytes.len() < 3 || bytes.len() > 256 {
        return false;
    }
    let negative = bytes[0] == b'-';
    let start = if negative || bytes[0] == b'+' { 1 } else { 0 };
    let max = if negative {
        9_223_372_036_854_775_808_u128
    } else {
        i64::MAX as u128
    };
    let mut sep = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            sep <= bytes.len(),
            forall|i: int| 0 <= i < sep ==> #[trigger] bytes@[i] != 58,
        decreases bytes.len() - sep
    ))]
    while sep < bytes.len() && bytes[sep] != b':' {
        sep += 1;
    }
    if sep <= start || sep + 1 >= bytes.len() {
        return false;
    }

    let mut i = start;
    let mut magnitude = 0_u128;
    // Once the prefix is too large, retain an overflow marker. Appending a
    // decimal digit cannot make a nonnegative magnitude smaller.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            3 <= bytes.len() <= 256,
            start == sign_end(bytes@), max == max_magnitude(bytes@),
            start < sep && sep + 1 < bytes.len(),
            start <= i <= sep, magnitude <= max + 1,
            first_colon(bytes@, sep as int),
            all_digits(bytes@, start as int, i as int),
            magnitude == if decimal_value(bytes@, start as int, i as int) <= max {
                decimal_value(bytes@, start as int, i as int)
            } else { max + 1 },
        decreases sep - i
    ))]
    while i < sep {
        let b = bytes[i];
        if !b.is_ascii_digit() {
            return false;
        }
        magnitude = (magnitude * 10 + u128::from(b - b'0')).min(max + 1);
        i += 1;
    }
    magnitude <= max
}

/// Only requests_only requires an actor. Excluding successful reads
/// has no effect on validation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures query_result(requests, actor, limit, cursor, times, r)))]
pub fn query(
    requests: bool,
    actor: Option<Text>,
    limit: u32,
    cursor: Option<&[u8]>,
    times: Result<(), TimeError>,
) -> Result<(), QueryError> {
    if requests
        && !matches!(actor, Some(a) if a.bytes > 0 && a.bytes <= 256 && a.trimmed && !a.control)
    {
        return Err(QueryError::Actor);
    }
    if !(1..=super::MAX_ACTIVITY_LIMIT).contains(&limit) {
        return Err(QueryError::Limit);
    }
    if let Some(bytes) = cursor {
        if !cursor_ok(bytes) {
            return Err(QueryError::Cursor);
        }
    }
    match times {
        Ok(()) => Ok(()),
        Err(error) => Err(QueryError::Time(error)),
    }
}
