mod dispatch;
mod identifiers;

pub use dispatch::{record_mutation_attempt, workspace_removal_audit, WorkspaceRemovalAudit};

#[cfg(verus_keep_ghost)]
include!("runtime_request_audit_spec.rs");

use identifiers::optional_identifier;

/// Tracing target shared by the serving startup marker and outbound attempt records.
pub const TARGET: &str = "cma::runtime_request_audit";

/// Literal ASCII startup coverage line emitted once by each serving AM container.
pub const STARTUP_MARKER: &str = "runtime_request_audit_started";

/// Emit the identifier-only outbound Workspace removal attempt record.
/// Omits optional identifiers when unavailable and never logs headers,
/// credentials, tokens, URLs, bodies, Workspace names, or error text.
// formal: core — Emit one root-scoped identifier-only event and omit empty or absent optional identifiers. | diagnostic boundary | Apply the checked optional rule to each field and exercise the tracing event at the public boundary. | runtime_request_audit::identifiers::optional_identifier
pub fn record_remove_workspace_attempt(
    workspace_id: &str,
    sandbox_id: Option<&str>,
    rt_op_id: Option<&str>,
) {
    let sandbox_id = optional_identifier(sandbox_id).map(tracing::field::display);
    let rt_op_id = optional_identifier(rt_op_id).map(tracing::field::display);
    tracing::info!(
        target: TARGET,
        parent: None,
        workspace_id = %workspace_id,
        sandbox_id,
        rt_op_id,
        "runtime_request_attempt POST /runtime/workspaces/remove"
    );
}
