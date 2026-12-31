//! Qualify the original parent status and recorded Workspace receipt text.
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_workspace_rules_spec.rs");

// Rule — The cold Workspace receipt may publish only while its parent is Provisioning.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures cold_workspace_parent_accepts_rule(status, accepted)))]
pub fn cold_workspace_parent_accepts(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Provisioning)
}

// Rule — A computed Workspace receipt field must be present and exactly equal to the original field.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures cold_workspace_receipt_field_rule(computed, original, accepted)))]
pub fn cold_workspace_receipt_field(computed: Option<&str>, original: &str) -> bool {
    computed == Some(original)
}
