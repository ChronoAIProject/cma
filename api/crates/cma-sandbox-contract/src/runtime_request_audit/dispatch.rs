#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("dispatch_spec.rs");

use super::record_remove_workspace_attempt;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRemovalAudit<'a> {
    pub workspace_id: &'a str,
    pub sandbox_id: &'a str,
    pub rt_op_id: &'a str,
}

// Rule — Bind the audit fields to the original removal and dispatch provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(audit =>
    ensures workspace_removal_audit_rule(removal, sandbox_id, audit),
))]
pub fn workspace_removal_audit<'a>(
    removal: Option<(&'a str, &'a str)>,
    sandbox_id: &'a str,
) -> Option<WorkspaceRemovalAudit<'a>> {
    match removal {
        Some((workspace_id, rt_op_id)) => Some(WorkspaceRemovalAudit {
            workspace_id,
            sandbox_id,
            rt_op_id,
        }),
        None => None,
    }
}

// formal: core — Emit one Workspace removal audit from its original dispatch fields. | Tracing boundary | Apply the proved field selection and the existing optional-identifier filtering. | runtime_request_audit::dispatch::workspace_removal_audit
pub fn record_mutation_attempt(removal: Option<(&str, &str)>, sandbox_id: &str) {
    if let Some(audit) = workspace_removal_audit(removal, sandbox_id) {
        record_remove_workspace_attempt(
            audit.workspace_id,
            Some(audit.sandbox_id),
            Some(audit.rt_op_id),
        );
    }
}
