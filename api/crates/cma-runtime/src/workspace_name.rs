//! Bind Workspace operation names to the supplied Workspace and operation kind.

#[cfg(verus_keep_ghost)]
include!("workspace_name_spec.rs");

use crate::admission::workspace_identity;

/// Render the complete versioned name from its two original fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_versioned_name_rule(workspace, kind, result@)))]
pub fn workspace_versioned_name(workspace: &str, kind: &str) -> String {
    let mut name = "workspace:".to_owned();
    name.push_str(workspace);
    name.push_str(":");
    name.push_str(kind);
    name.push_str(":v1");
    name
}

/// Bind the operation and digest to this Workspace, allowing the exact setup alias.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_rendered_identity_rule(workspace, kind, operation@, digest@, allowed)))]
pub fn workspace_rendered_identity_allowed(
    workspace: &str,
    kind: &str,
    operation: &[u8],
    digest: &[u8],
) -> bool {
    let primary = workspace_versioned_name(workspace, kind);
    let credentials = workspace_versioned_name(workspace, "credential-setup");
    workspace_identity(
        workspace.as_bytes(),
        kind.as_bytes(),
        operation,
        primary.as_str().as_bytes(),
        credentials.as_str().as_bytes(),
        digest,
    )
}
