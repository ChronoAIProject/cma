use cma_operation_runner::{
    fenced_timeout::create_workspace_memory_custody::*,
    writer::{PublicationParent, PublicationTarget},
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn memory_claim_reads_only_the_present_pair() {
    assert!(matches!(
        memory_claim_lookup::<u64, u64>(MemoryClaimLookup::Workspace(None)),
        MemoryClaimNext::Absent
    ));
    assert!(matches!(
        memory_claim_lookup::<u64, u64>(MemoryClaimLookup::Workspace(Some(7))),
        MemoryClaimNext::ReadParent(7)
    ));
    assert!(matches!(
        memory_claim_lookup::<u64, u64>(MemoryClaimLookup::Parent {
            workspace: 7,
            parent: None
        }),
        MemoryClaimNext::ParentMissing
    ));
    assert!(matches!(
        memory_claim_lookup(MemoryClaimLookup::Parent {
            workspace: 7,
            parent: Some(9)
        }),
        MemoryClaimNext::CheckEligibility {
            workspace: 7,
            parent: 9
        }
    ));
}

#[test]
fn memory_expiry_is_requested_only_after_exact_content() {
    assert!(
        memory_workspace_expiry_read(MemoryWorkspaceContent::MissingWork, |_: u64, _| panic!(
            "missing work cannot compare contents"
        ))
        .is_none()
    );
    let compare = |claimed| MemoryWorkspaceContent::Compare {
        expiry: MemoryWorkspaceExpiry {
            stamp: "expiry",
            holder: "holder",
        },
        current: 7,
        claimed,
    };
    assert!(memory_workspace_expiry_read(compare(9), |a, b| a == b).is_none());
    let expiry = memory_workspace_expiry_read(compare(7), |a, b| a == b).unwrap();
    assert_eq!((expiry.stamp, expiry.holder), ("expiry", "holder"));
}

fn numbered() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "workspace:w:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap()
}

#[test]
fn memory_live_recheck_preserves_parser_failure_and_both_deadlines() {
    let lease = numbered();
    let check = |expiry, now| {
        memory_workspace_live(expiry, WorkspaceStatus::Preparing, "member", &lease, now)
    };
    assert!(check(Ok(2000), 1999).is_ok());
    assert!(matches!(
        check(Ok(2000), 2000),
        Err(MemoryWorkspaceCustodyError::Conflict)
    ));
    assert!(matches!(
        check(Ok(i64::MAX), lease.lease_until_ms),
        Err(MemoryWorkspaceCustodyError::Conflict)
    ));
    assert!(matches!(
        check(Err("original parser error"), lease.lease_until_ms),
        Err(MemoryWorkspaceCustodyError::Observation(
            "original parser error"
        ))
    ));
}

fn parent(revision: u64) -> PublicationParent<'static> {
    PublicationParent {
        revision,
        status: SandboxStatus::Active,
        key_generation: 11,
        lease: None,
    }
}

#[test]
fn actual_target_error_precedes_parent_mismatch() {
    assert_eq!(
        memory_workspace_parent_target::<_, u64>(Ok(19), parent(7), parent(7)).unwrap(),
        19
    );
    assert!(matches!(
        memory_workspace_parent_target::<_, u64>(Ok(19), parent(7), parent(8)),
        Err(MemoryWorkspaceCustodyError::Conflict)
    ));
    assert!(matches!(
        memory_workspace_parent_target::<u64, _>(
            Err("original corrupt target"),
            parent(7),
            parent(8)
        ),
        Err(MemoryWorkspaceCustodyError::Observation(
            "original corrupt target"
        ))
    ));
}

fn target(generation: u64, home: &str) -> PublicationTarget<'_> {
    PublicationTarget {
        runtime: "runtime",
        generation,
        boot: "boot",
        home,
    }
}

#[test]
fn supplied_target_error_and_mismatch_precede_the_pin() {
    assert!(memory_workspace_target::<u64>(target(7, "home"), Ok(target(7, "home"))).is_ok());
    assert!(matches!(
        memory_workspace_target::<u64>(target(7, "home"), Ok(target(8, "home"))),
        Err(MemoryWorkspaceCustodyError::Conflict)
    ));
    assert!(matches!(
        memory_workspace_target(target(7, "home"), Err("original corrupt supplied target")),
        Err(MemoryWorkspaceCustodyError::Observation(
            "original corrupt supplied target"
        ))
    ));
}

#[test]
fn memory_custody_retains_only_current_write_and_original_fences() {
    let lease = numbered();
    let origin = lease.originating_fence();
    let mut replaced = lease.clone();
    replaced.op_fence += 1;
    assert_eq!(
        memory_workspace_authority(37, &lease, &lease, origin),
        Some(37)
    );
    assert_eq!(
        memory_workspace_authority(37, &lease, &replaced, origin),
        None
    );
    assert_eq!(
        memory_workspace_authority(37, &lease, &lease, origin + 1),
        None
    );
}

#[test]
fn memory_pin_releases_exact_effect_only_on_all_coordinates() {
    assert_eq!(
        memory_workspace_pin(43, Some(target(7, "home")), target(7, "home")),
        Some(43)
    );
    assert_eq!(memory_workspace_pin(43, None, target(7, "home")), None);
    assert_eq!(
        memory_workspace_pin(43, Some(target(7, "other")), target(7, "home")),
        None
    );
}
