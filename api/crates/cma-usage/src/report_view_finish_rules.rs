#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_view_finish_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_finish_counts_rule(
    expected, rows, charts, stored_rows, stored_charts, result,
)))]
pub fn view_finish_counts(
    expected: u64,
    rows: u64,
    charts: u64,
    stored_rows: Option<i64>,
    stored_charts: Option<i64>,
) -> bool {
    let minimum_charts = (rows as u128) * 3;
    let chart_floor = if minimum_charts > u64::MAX as u128 {
        u64::MAX as u128
    } else {
        minimum_charts
    };
    expected == rows
        && signed_count(rows) == stored_rows
        && signed_count(charts) == stored_charts
        && charts as u128 >= chart_floor
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_count_rule(count, result)))]
pub fn signed_count(count: u64) -> Option<i64> {
    if count > i64::MAX as u64 {
        None
    } else {
        Some(count as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    view_finish_lifetime_rule(expires, leased, at, result)
))]
pub fn view_finish_lifetime(expires: u64, leased: u64, at: u64) -> bool {
    expires > at && expires == leased
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ViewFinish<'a> {
    pub key: &'a str,
    pub revision: i64,
    pub report: &'a str,
    pub generation: i64,
    pub generated_at: i64,
    pub expiry: i64,
    pub retire_after: i64,
    pub state: &'static str,
    pub publish_latest: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures view_finish_rule(
    key, revision, report, generation, at, expires, success, &result,
)))]
pub fn view_finish<'a>(
    key: &'a str,
    revision: i64,
    report: &'a str,
    generation: i64,
    at: u64,
    expires: u64,
    success: bool,
) -> ViewFinish<'a> {
    ViewFinish {
        key,
        revision,
        report,
        generation,
        generated_at: at as i64,
        expiry: expires as i64,
        retire_after: if success { expires as i64 } else { at as i64 },
        state: if success { "view_ready" } else { "view_failed" },
        publish_latest: success,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    view_finish_ack_rule(matched, result)
))]
pub fn view_finish_ack(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const READ_GRACE_SECONDS: u64 = 30;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    view_previous_retirement_rule(at, result)
))]
pub fn view_previous_retirement(at: u64) -> Option<u64> {
    at.checked_add(READ_GRACE_SECONDS)
}
