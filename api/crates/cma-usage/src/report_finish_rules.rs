#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_finish_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_finish_counts_rule(expected, rows, charts, stored_rows, stored_charts, result)
))]
pub fn report_finish_counts(
    expected: u64,
    rows: u64,
    charts: u64,
    stored_rows: Option<i64>,
    stored_charts: Option<i64>,
) -> bool {
    expected == rows
        && i64::try_from(rows).ok() == stored_rows
        && i64::try_from(charts).ok() == stored_charts
        && charts >= rows.saturating_mul(3)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_finish_lifetime_rule(expires, leased_expires, now, result)
))]
pub fn report_finish_lifetime(expires: u64, leased_expires: u64, now: u64) -> bool {
    expires > now && expires == leased_expires
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportFinish {
    pub state: &'static str,
    pub complete: bool,
    pub retired_at: Option<u64>,
    pub publish_pointer: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_finish_plan_rule(retention, success, result)
))]
pub fn report_finish_plan(retention: Option<(u64, u64)>, success: bool) -> ReportFinish {
    let (state, retired_at) = match (retention, success) {
        (Some((expires, _)), true) => ("view_ready", Some(expires)),
        (Some((_, generated_at)), false) => ("view_failed", Some(generated_at)),
        (None, true) => ("ready", None),
        (None, false) => ("failed", None),
    };
    ReportFinish {
        state,
        complete: success,
        retired_at,
        publish_pointer: retention.is_some() && success,
    }
}
