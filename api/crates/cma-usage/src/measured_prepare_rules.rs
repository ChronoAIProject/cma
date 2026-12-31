//! The rules for measured snapshot preparation.
use crate::{
    measured_completeness_rules::optional_measured_text, report_view_finish_rules::signed_count,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_prepare_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(aligned =>
    ensures measured_prepare_boundary_rule(now, lookback, aligned)
))]
pub fn measured_prepare_boundary(now: u64, lookback: u64) -> u64 {
    let seconds = now.saturating_sub(lookback);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(seconds as int, 60);
    }
    seconds / 60 * 60
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MeasuredPrepareMinute {
    pub minute: u64,
    pub replay: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_minute_rule(now, capture_start, next_minute, replay_minute, replay_turn, selected)
))]
pub fn measured_prepare_minute(
    now: u64,
    capture_start: u64,
    next_minute: u64,
    replay_minute: u64,
    replay_turn: bool,
) -> Option<MeasuredPrepareMinute> {
    let closed_before = measured_prepare_boundary(now, 120);
    let automatic_floor = measured_prepare_boundary(now, 30 * 86_400);
    let replay_at = replay_minute.max(capture_start.max(automatic_floor));
    let replay = (replay_turn || next_minute >= closed_before) && replay_at < next_minute;
    let minute = if replay { replay_at } else { next_minute };
    if minute >= closed_before {
        return None;
    }
    Some(MeasuredPrepareMinute { minute, replay })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredStoredBinding<'a> {
    pub id: Option<&'a str>,
    pub revision: Option<i64>,
    pub physical_key: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredDecodedBinding<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub physical_key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_prepare_binding_header_rule(stored, decoded, accepted)
))]
pub fn measured_prepare_binding_header(
    stored: &MeasuredStoredBinding<'_>,
    decoded: &MeasuredDecodedBinding<'_>,
) -> bool {
    if !optional_measured_text(stored.id, Some(decoded.id)) {
        return false;
    }
    let Some(revision) = signed_count(decoded.revision) else {
        return false;
    };
    stored.revision == Some(revision)
        && optional_measured_text(stored.physical_key, Some(decoded.physical_key))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredResourceMerge {
    pub use_incoming: bool,
    pub hold: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_prepare_runtime_merge_rule(existing, incoming, plan)
))]
pub fn measured_prepare_runtime_merge(
    existing: (Option<&str>, Option<u64>),
    incoming: (Option<&str>, Option<u64>),
) -> MeasuredResourceMerge {
    if existing.0.is_some()
        && (!optional_measured_text(existing.0, incoming.0) || existing.1 != incoming.1)
    {
        return MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_runtime_incarnations"),
        };
    }
    MeasuredResourceMerge {
        use_incoming: true,
        hold: if incoming.0.is_none() || incoming.1.is_none() {
            Some("logical_runtime_missing")
        } else {
            None
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_prepare_home_merge_rule(existing, incoming, plan)
))]
pub fn measured_prepare_home_merge(
    existing: (Option<&str>, Option<&str>),
    incoming: (Option<&str>, Option<&str>),
) -> MeasuredResourceMerge {
    if existing.0.is_some()
        && (!optional_measured_text(existing.0, incoming.0)
            || !optional_measured_text(existing.1, incoming.1))
    {
        return MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations"),
        };
    }
    MeasuredResourceMerge {
        use_incoming: true,
        hold: if incoming.0.is_none() || incoming.1.is_none() {
            Some("logical_home_missing")
        } else {
            None
        },
    }
}
