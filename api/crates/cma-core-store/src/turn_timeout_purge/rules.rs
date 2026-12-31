//! Exact stored and decoded ownership checks for retired Sandbox purge.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PurgeSelector<'a> {
    pub disjunction: &'static str,
    pub mirrored_field: &'static str,
    pub retained_field: &'static str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_timeout_purge_selector_rule(sandbox, result)))]
pub fn purge_selector(sandbox: &str) -> PurgeSelector<'_> {
    PurgeSelector {
        disjunction: "$or",
        mirrored_field: "sandbox_id",
        retained_field: "record.sandbox_id",
        sandbox,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TimeoutShape {
    Absent,
    Invalid,
    Present,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RowDisposition {
    Allow,
    Refuse,
    Decode,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_timeout_purge_row_rule(sandbox, mirrored, retained, shape, result)
))]
pub fn classify_row(
    sandbox: &str,
    mirrored: Option<&str>,
    retained: Option<&str>,
    shape: TimeoutShape,
) -> RowDisposition {
    let (Some(mirrored), Some(retained)) = (mirrored, retained) else {
        return RowDisposition::Refuse;
    };
    if mirrored != sandbox || retained != sandbox {
        return RowDisposition::Refuse;
    }
    match shape {
        TimeoutShape::Absent => RowDisposition::Allow,
        TimeoutShape::Invalid => RowDisposition::Refuse,
        TimeoutShape::Present => RowDisposition::Decode,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_timeout_purge_decoded_rule(sandbox, observed, has_timeout, result)
))]
pub fn decoded_row_matches(sandbox: &str, observed: &str, has_timeout: bool) -> bool {
    observed == sandbox && has_timeout
}

/// A decoded Agent may be purged only after its own retained timeout has settled.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_timeout_purge_settled_rule(sandbox, observed, has_timeout, blocks, result)
))]
pub fn decoded_row_purgeable(
    sandbox: &str,
    observed: &str,
    has_timeout: bool,
    blocks: bool,
) -> bool {
    decoded_row_matches(sandbox, observed, has_timeout) && !blocks
}
