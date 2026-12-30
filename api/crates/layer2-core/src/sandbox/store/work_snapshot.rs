//! Content equality for records whose authority expiry can advance independently.

use cma_operation_runner::memory_write::{ordinary_renews, OrdinaryCustody};

/// Read-only reconciliation accepts the exact committed content after renewal
/// or expiry. It never authorizes another mutation or another effect dispatch.
pub fn sandbox_content_matches(
    actual: Option<&crate::sandbox::Sandbox>,
    expected: &crate::sandbox::Sandbox,
) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    if actual
        .work
        .lease
        .iter()
        .chain(expected.work.lease.iter())
        .any(|lease| crate::seconds_from_rfc3339(&lease.expires_at).is_none())
    {
        return false;
    }
    let mut expected = expected.clone();
    if let (Some(old), Some(now)) = (&mut expected.work.lease, &actual.work.lease) {
        if old.holder == now.holder && old.fence == now.fence && old.expires_at <= now.expires_at {
            old.expires_at.clone_from(&now.expires_at);
        }
    }
    actual == &expected
}

// formal: blocked — Compare the legacy aggregate with derived equality after decoding UTC stamps and normalizing ordinary renewal. | create_workspace_claim_orders_through_memory_store
pub fn workspace_content_matches(
    actual: Option<&crate::sandbox::Workspace>,
    expected: &crate::sandbox::Workspace,
) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    if actual
        .work
        .lease
        .iter()
        .chain(expected.work.lease.iter())
        .any(|lease| crate::seconds_from_rfc3339(&lease.expires_at).is_none())
    {
        return false;
    }
    let mut expected = expected.clone();
    // A claimed Workspace can carry the numbered lease separately from its
    // persisted aggregate. Callers check numbered authority at the write.
    if actual.operation_lease().is_none() {
        expected.hydrate_operation_lease(None);
    }
    if let (Some(old), Some(now)) = (&mut expected.work.lease, &actual.work.lease) {
        if ordinary_renews(ordinary_custody(old), ordinary_custody(now)) {
            old.expires_at.clone_from(&now.expires_at);
        }
    }
    actual == &expected
}

// formal: no decision — Borrow the three fields of the ordinary work lease.
fn ordinary_custody(lease: &crate::sandbox::WorkspaceWorkLease) -> OrdinaryCustody<'_> {
    OrdinaryCustody {
        holder: &lease.holder,
        fence: lease.fence,
        expiry: &lease.expires_at,
    }
}
