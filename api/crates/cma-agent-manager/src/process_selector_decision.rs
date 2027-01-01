//! Validate exact audit subjects and split the staging suggestion target.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_selector_decision_spec.rs");

use crate::access_config_decision::valid_access_agent_id;
use crate::startup_gate_decision::canonical_canary_id;

// Rule — A configured service subject carries 1–256 bytes and no projected trimming or controls.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures audit_subject_rule(raw, trimmed, has_control, valid),
))]
pub fn audit_subject_valid(raw: &str, trimmed: &str, has_control: bool) -> bool {
    let length = raw.len();
    length != 0 && length <= 256 && raw == trimmed && !has_control
}

// Rule — A staged suggestion target puts the exact Sandbox ID before the exact Agent ID.
#[cfg_attr(verus_keep_ghost, verus_spec(separator => ensures suggestion_target_rule(raw@, separator)))]
pub fn suggestion_target_separator(raw: &[u8]) -> Option<usize> {
    if raw.len() != 73 || raw[36] != b',' {
        return None;
    }
    if !canonical_canary_id(&raw[..36]) || !valid_access_agent_id(&raw[37..73]) {
        return None;
    }
    Some(36)
}
