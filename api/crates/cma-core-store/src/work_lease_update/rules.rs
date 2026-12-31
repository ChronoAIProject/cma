//! Select compatibility clauses for a submitted work replacement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkFormatFields {
    pub authority_protocol: bool,
    pub historical_step: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_work_step_rule(lifecycle, work, result)))]
pub fn retain_work_step(lifecycle: bool, work: Option<WorkFormatFields>) -> bool {
    lifecycle
        && matches!(
            work,
            Some(WorkFormatFields {
                authority_protocol: false,
                historical_step: false
            })
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_short_rule(protocol, result)))]
pub fn acquisition_is_short(protocol: Option<&str>) -> bool {
    matches!(protocol, Some(name) if name == "renewed_v1")
}
