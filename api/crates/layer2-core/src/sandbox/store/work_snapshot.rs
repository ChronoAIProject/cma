//! Content equality for records whose authority expiry can advance independently.

use cma_operation_runner::memory_write::{
    compared_custody, compared_expiry, ComparedExpiry, OrdinaryCustody,
};

/// Read-only reconciliation accepts the exact committed content after renewal
/// or expiry. It never authorizes another mutation or another effect dispatch.
// formal: blocked — Take the stored expiry only for a readable renewal, then compare the whole record. | derived Sandbox equality | Decided by cma_operation_runner::memory_write::compared_expiry. | sandbox::stored_selection_tests::a_stored_sandbox_may_differ_only_by_a_renewed_expiry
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

// formal: blocked — Take the stored expiry only for a readable renewal, then compare the whole record. | derived Workspace equality | Decided by cma_operation_runner::memory_write::compared_expiry and cma_operation_runner::memory_write::compared_custody. | sandbox::stored_selection_tests::a_stored_workspace_may_lack_the_numbered_lease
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
