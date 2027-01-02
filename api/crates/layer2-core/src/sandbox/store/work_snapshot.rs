//! Content equality for records whose authority expiry can advance independently.

use cma_operation_runner::memory_write::{
    compared_custody, compared_expiry, ComparedExpiry, OrdinaryCustody,
};

/// Read-only reconciliation accepts the exact committed content after renewal
/// or expiry. It never authorizes another mutation or another effect dispatch.
// formal: blocked — Take the stored expiry only for a readable renewal, then compare the whole record. | cross-crate call and derived Sandbox equality | Decided by cma_operation_runner::memory_write::compared_expiry. A renewal has the same holder and fence, so only the expiry is taken. | sandbox::store::work_snapshot_tests::a_sandbox_may_only_have_a_later_expiry_of_the_same_lease
pub fn sandbox_content_matches(
    actual: Option<&crate::sandbox::Sandbox>,
    expected: &crate::sandbox::Sandbox,
) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let compared = compared_expiry(
        actual.work.lease.as_ref().map(sandbox_custody),
        expected.work.lease.as_ref().map(sandbox_custody),
        readable_expiry,
    );
    if compared == ComparedExpiry::Unreadable {
        return false;
    }
    let mut expected = expected.clone();
    if compared == ComparedExpiry::Stored {
        expected.work.lease.clone_from(&actual.work.lease);
    }
    actual == &expected
}

// formal: blocked — Take the stored expiry only for a readable renewal, then compare the whole record. | cross-crate call and derived Workspace equality | Decided by cma_operation_runner::memory_write::compared_expiry and cma_operation_runner::memory_write::compared_custody. A numbered lease is left out of the comparison when the stored Workspace carries none, see only_a_stored_numbered_lease_is_compared. | sandbox::store::work_snapshot_tests::a_workspace_may_only_have_a_later_expiry_of_the_same_lease
pub fn workspace_content_matches(
    actual: Option<&crate::sandbox::Workspace>,
    expected: &crate::sandbox::Workspace,
) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let compared = compared_expiry(
        actual.work.lease.as_ref().map(workspace_custody),
        expected.work.lease.as_ref().map(workspace_custody),
        readable_expiry,
    );
    if compared == ComparedExpiry::Unreadable {
        return false;
    }
    let mut expected = expected.clone();
    // A claimed Workspace can carry the numbered lease separately from its
    // persisted aggregate. Callers check numbered authority at the write.
    let numbered = compared_custody(
        actual.operation_lease(),
        expected.operation_lease().cloned(),
    );
    expected.hydrate_operation_lease(numbered);
    if compared == ComparedExpiry::Stored {
        expected.work.lease.clone_from(&actual.work.lease);
    }
    actual == &expected
}

// formal: no decision — Ask the shared UTC parser.
fn readable_expiry(stamp: &str) -> bool {
    crate::seconds_from_rfc3339(stamp).is_some()
}

// formal: no decision — Borrow the three fields of the Sandbox work lease.
fn sandbox_custody(lease: &crate::sandbox::SandboxWorkLease) -> OrdinaryCustody<'_> {
    OrdinaryCustody {
        holder: &lease.holder,
        fence: lease.fence,
        expiry: &lease.expires_at,
    }
}

// formal: no decision — Borrow the three fields of the Workspace work lease.
fn workspace_custody(lease: &crate::sandbox::WorkspaceWorkLease) -> OrdinaryCustody<'_> {
    OrdinaryCustody {
        holder: &lease.holder,
        fence: lease.fence,
        expiry: &lease.expires_at,
    }
}
