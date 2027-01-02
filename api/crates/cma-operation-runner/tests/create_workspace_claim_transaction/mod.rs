use cma_operation_runner::fenced_timeout::create_workspace_claim_transaction::*;
use cma_operation_runner::transaction::{
    finish_claim, floor_retained, parent_locked, parent_permit, scope_permit, stage_work,
    ClaimPlacement, StagedWork,
};
use cma_operation_runner::writer::{Commit, ParentSnapshot, WorkSchedule};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    placement::WorkScope,
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn claim_finish_distinguishes_commit_orphan_and_abort() {
    assert!(matches!(
        workspace_claim_finish::<_, u64, u64>(Ok(WorkspaceClaimStage::Claimed(61))),
        WorkspaceClaimFinish::Commit(61)
    ));
    assert!(matches!(
        workspace_claim_finish::<u64, _, u64>(Ok(WorkspaceClaimStage::ParentMissing(Some(27)))),
        WorkspaceClaimFinish::AbortOrphan(Some(27))
    ));
    assert!(matches!(
        workspace_claim_finish::<u64, Option<u64>, u64>(Ok(WorkspaceClaimStage::ParentMissing(
            None
        ))),
        WorkspaceClaimFinish::AbortOrphan(None)
    ));
    assert!(matches!(
        workspace_claim_finish::<u64, u64, u64>(Ok(WorkspaceClaimStage::Declined)),
        WorkspaceClaimFinish::Abort(Ok(()))
    ));
    assert!(matches!(
        workspace_claim_finish::<u64, u64, _>(Err(89)),
        WorkspaceClaimFinish::Abort(Err(89))
    ));
}

fn staged_work() -> StagedWork<u64> {
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: 7,
        buckets: &[4],
        placement_revision: 3,
    };
    let permit = scope_permit(
        &scope,
        7,
        ClaimPlacement {
            revision: 3,
            shard: 4,
            canonical_shard: 4,
            candidate_parent: "sandbox",
            workspace_parent: "sandbox",
        },
        WorkSchedule {
            status: WorkspaceStatus::Preparing,
            ready_at: "2030-01-01T00:00:00Z",
            lease_until: None,
        },
        "2030-01-01T00:00:00Z",
    )
    .unwrap();
    let parent = parent_permit(
        permit,
        ParentSnapshot {
            parent_owner: "owner",
            workspace_owner: "owner",
            create_owns_workspace: false,
            archive_pending: false,
            capturing: false,
            deferred: false,
            bootstrap_ready: false,
            status: SandboxStatus::Active,
        },
        33,
    )
    .unwrap();
    let floor = floor_retained(parent_locked(parent, 1).unwrap(), Ok::<(), u64>(())).unwrap();
    stage_work(floor, Some(61)).unwrap()
}

#[test]
fn numbered_claim_routes_exact_write_and_error() {
    let selected = workspace_numbered_claim::<_, u64, u64, u64>(staged_work(), Ok(true)).unwrap();
    let WorkspaceClaimStage::Claimed(claim) = selected else {
        panic!("applied claim must commit");
    };
    assert_eq!(finish_claim(claim, Commit::<u64>::Committed), Ok(Some(61)));
    assert!(matches!(
        workspace_numbered_claim::<_, u64, u64, u64>(staged_work(), Ok(false)),
        Ok(WorkspaceClaimStage::Declined)
    ));
    assert!(matches!(
        workspace_numbered_claim::<_, u64, u64, u64>(
            staged_work(),
            Err(WorkspaceNumberedFault::Domain(27))
        ),
        Err(WorkspaceClaimFailure::Domain(27))
    ));
    assert!(matches!(
        workspace_numbered_claim::<_, u64, u64, u64>(
            staged_work(),
            Err(WorkspaceNumberedFault::Driver {
                error: 31,
                transient: true
            })
        ),
        Ok(WorkspaceClaimStage::Declined)
    ));
    assert!(matches!(
        workspace_numbered_claim::<_, u64, u64, u64>(
            staged_work(),
            Err(WorkspaceNumberedFault::Driver {
                error: 33,
                transient: false
            })
        ),
        Err(WorkspaceClaimFailure::Driver(33))
    ));
}

#[test]
fn paired_hydration_requires_exact_returned_fence() {
    let lease = ActiveOpLease::successor(
        None,
        "workspace:w:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    let fence = lease.op_fence;
    let plan = workspace_claim_hydration(Some(fence), Some(7), lease.clone(), "expiry".into())
        .unwrap()
        .unwrap();
    assert_eq!(plan.ordinary, 7);
    assert_eq!(plan.numbered, lease);
    assert_eq!(plan.expiry, "expiry");
    assert!(matches!(
        workspace_claim_hydration::<u64>(Some(fence), None, lease.clone(), "expiry".into()),
        Err(WorkspaceClaimHydrationError::MissingOrdinary)
    ));
    assert!(matches!(
        workspace_claim_hydration::<u64>(Some(fence + 1), None, lease.clone(), "expiry".into()),
        Ok(None)
    ));
    assert!(matches!(
        workspace_claim_hydration(None, Some(8), lease, "expiry".into()),
        Ok(None)
    ));
}
