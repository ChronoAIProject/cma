use cma_operation_runner::memory_write::{
    memory_workspace_renewal, memory_workspace_renewal_expiry, MemoryWorkspaceRenewal,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[test]
fn memory_numbered_renewal_keeps_the_original_lease() {
    let kind = MajorOpKind::RemoveWorkspace;
    let lease = ActiveOpLease::successor(None, "original".into(), kind, "owner".into(), 0).unwrap();
    for (expected, holder, at) in [
        (None, "owner", 1_000),
        (Some(MajorOpKind::CreateWorkspace), "owner", 1_000),
        (Some(kind), "other", 1_000),
        (Some(kind), "owner", 5_000),
    ] {
        assert!(matches!(
            memory_workspace_renewal(expected, Some(&lease), holder, at),
            MemoryWorkspaceRenewal::Decline
        ));
    }
    assert!(matches!(
        memory_workspace_renewal(Some(kind), None, "owner", 1_000),
        MemoryWorkspaceRenewal::Decline
    ));
    assert!(matches!(
        memory_workspace_renewal(None, None, "owner", 1_000),
        MemoryWorkspaceRenewal::Legacy
    ));
    let MemoryWorkspaceRenewal::Numbered(renewed) =
        memory_workspace_renewal(Some(kind), Some(&lease), "owner", 1_000)
    else {
        panic!("a live lease can renew");
    };
    assert_eq!(renewed, lease.renew(1_000).unwrap());
    assert_eq!(renewed.lease_until_ms, 6_000);
}

#[test]
fn numbered_workspace_expiry_bounds_the_ordinary_grant() {
    let at = |seconds| format!("2027-01-02T01:00:{seconds:02}Z");
    for (current, requested, bound, expected) in [
        (1, 7, Some(5), 5),
        (7, 1, Some(5), 5),
        (1, 7, Some(7), 7),
        (7, 1, None, 7),
        (1, 7, None, 7),
        (7, 7, None, 7),
    ] {
        assert_eq!(
            memory_workspace_renewal_expiry(at(current), at(requested), bound.map(at)),
            at(expected)
        );
    }
}
