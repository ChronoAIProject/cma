use super::retained_decisions::sandbox;
use super::retained_revive_readback::{revive, unreachable_session, unreachable_store, NoRows};
use cma_core_store::retained_provider_readback::rules::PermitAction;
use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, retained_permit_request, retained_permit_route, stored_permit_use,
    PermitGeneration, PermitPurpose, PermitRuntime, StoredPermitUse,
};
use cma_core_store::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, QuiescenceTarget};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::{bson::Document, ClientSession};

impl OperationCommitReadback for NoRows {
    fn read_operation_commit<'a>(
        &'a self,
        _session: &'a ClientSession,
        _predicate: Document,
        _error: mongodb::error::Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>> {
        panic!("no commit was sent")
    }
}

const PURPOSES: [PermitPurpose; 2] = [PermitPurpose::Forward, PermitPurpose::ReviveRollback];
const PHASES: [OpExecPhase; 2] = [OpExecPhase::Executing, OpExecPhase::FencingRollback];

#[test]
fn each_retained_operation_has_its_own_permit() {
    let route = |purpose, kind, phase, newest| {
        retained_permit_route(purpose, kind, phase, 7, if newest { 7 } else { 8 }).map(|route| {
            (
                route.status,
                route.source,
                matches!(route.action, PermitAction::Suspend),
                route.effect,
                route.field,
                route.generation,
            )
        })
    };
    for phase in PHASES {
        for newest in [false, true] {
            assert_eq!(
                route(
                    PermitPurpose::Forward,
                    MajorOpKind::PauseSandbox,
                    phase,
                    newest
                ),
                Some((
                    SandboxStatus::Pausing,
                    PermitRuntime::Current,
                    true,
                    "pause.suspend",
                    "op_runtime_transition_permit",
                    PermitGeneration::Source
                ))
            );
            assert_eq!(
                route(
                    PermitPurpose::Forward,
                    MajorOpKind::ReviveSandbox,
                    phase,
                    newest
                ),
                Some((
                    SandboxStatus::Reviving,
                    PermitRuntime::Suspended,
                    false,
                    "revive.resume",
                    "op_runtime_transition_permit",
                    PermitGeneration::Source
                ))
            );
            assert_eq!(
                route(
                    PermitPurpose::ReviveRollback,
                    MajorOpKind::ReviveSandbox,
                    phase,
                    newest
                ),
                (phase == OpExecPhase::FencingRollback && newest).then_some((
                    SandboxStatus::Reviving,
                    PermitRuntime::Suspended,
                    true,
                    "revive.rollback_suspend",
                    "op_revive_rollback_suspend_permit",
                    PermitGeneration::Operation
                ))
            );
            for purpose in PURPOSES {
                assert!(route(purpose, MajorOpKind::UpdateSandboxImage, phase, newest).is_none());
            }
        }
    }
}

#[test]
fn a_fenced_operation_cannot_propose_its_forward_permit() {
    let sandbox = OperationResource::Sandbox;
    let agent = OperationResource::Agent("agent-a".into());
    for purpose in PURPOSES {
        for phase in PHASES {
            for proposed in [None, Some(&1_u8)] {
                let request = |resource, observed| {
                    retained_permit_request(
                        resource,
                        "sandbox-a",
                        observed,
                        purpose,
                        proposed,
                        phase,
                    )
                };
                assert_eq!(
                    request(&sandbox, "sandbox-a"),
                    !(purpose == PermitPurpose::Forward
                        && proposed.is_some()
                        && phase == OpExecPhase::FencingRollback)
                );
                assert!(!request(&agent, "sandbox-a"));
                assert!(!request(&sandbox, "sandbox-b"));
            }
        }
    }
}

#[test]
fn only_an_executing_operation_can_still_dispatch() {
    assert!(dispatch_open(OpExecPhase::Executing));
    assert!(!dispatch_open(OpExecPhase::FencingRollback));
}

#[test]
fn a_stored_forward_permit_never_changes() {
    let choose = |purpose, stored: Option<u8>, proposed: Option<u8>| {
        stored_permit_use(purpose, stored, proposed, |stored, proposed| {
            stored == proposed
        })
    };
    for purpose in PURPOSES {
        for proposed in [7, 8] {
            assert_eq!(
                choose(purpose, None, Some(proposed)),
                StoredPermitUse::Reserve
            );
        }
        for stored in [None, Some(7)] {
            assert_eq!(choose(purpose, stored, None), StoredPermitUse::Replay);
        }
        assert_eq!(choose(purpose, Some(7), Some(7)), StoredPermitUse::Replay);
    }
    assert_eq!(
        choose(PermitPurpose::Forward, Some(7), Some(8)),
        StoredPermitUse::Replay
    );
    assert_eq!(
        choose(PermitPurpose::ReviveRollback, Some(7), Some(8)),
        StoredPermitUse::Replace
    );
}

#[tokio::test]
async fn a_refused_permit_request_reads_no_row() {
    let store = unreachable_store().await;
    let expected = sandbox();
    let permit = RuntimeTransitionPermit {
        operation_id: "operation-a".into(),
        action: RuntimeTransitionAction::Resume,
        runtime: RuntimeHandle("runtime-a".into()),
        generation: 7,
        controller_uid: "controller-a".into(),
        resource_version: "1".into(),
    };
    let mut child = revive();
    child.resource = OperationResource::Agent("agent-a".into());
    let mut foreign = revive();
    foreign.sandbox_id.0.push('x');
    let mut fenced = revive();
    fenced.lease.phase = OpExecPhase::FencingRollback;
    for (ctx, proposed) in [(&child, None), (&foreign, None), (&fenced, Some(&permit))] {
        assert_eq!(
            store
                .retained_transition_permit(&NoRows, ctx, &expected, proposed)
                .await,
            Ok(Confirmed::Superseded)
        );
    }
    assert_eq!(
        store
            .retained_revive_rollback_permit(&NoRows, &revive(), &expected, Some(&permit))
            .await,
        Ok(Confirmed::Superseded)
    );
    // A Revive without its suspended runtime has nothing to resume.
    let mut unsourced = expected.clone();
    unsourced.lifecycle.suspended_runtime = None;
    assert_eq!(
        store
            .retained_transition_permit(&NoRows, &revive(), &unsourced, None)
            .await,
        Err(SandboxStoreError::Conflict)
    );

    // A Pause without its retained runtime target has no Suspend to replay.
    assert!(matches!(
        revive().quiescence_target,
        QuiescenceTarget::Allocation { .. }
    ));
    assert_eq!(
        store.read_pause_suspend_replay(&NoRows, &revive()).await,
        Ok(None)
    );
    assert_eq!(
        store.read_revive_resume_replay(&NoRows, &child).await,
        Ok(None)
    );
}

#[tokio::test]
async fn a_refused_revive_start_reads_no_row() {
    let (_, store, mut session) = unreachable_session().await;
    let expected = sandbox();
    let permit = RuntimeTransitionPermit {
        operation_id: "operation-a".into(),
        action: RuntimeTransitionAction::Resume,
        runtime: RuntimeHandle("runtime-a".into()),
        generation: 7,
        controller_uid: "controller-a".into(),
        resource_version: "1".into(),
    };

    let mut child = revive();
    child.resource = OperationResource::Agent("agent-a".into());
    let mut pause = revive();
    pause.lease.op_kind = MajorOpKind::PauseSandbox;
    let mut rollback = revive();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let mut wrong_target = revive();
    wrong_target.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
    };

    for refused in [&child, &pause, &rollback, &wrong_target] {
        assert_eq!(
            store
                .read_revive_resume_start(&NoRows, refused, &expected, &permit, &mut session)
                .await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert!(matches!(
        store
            .read_revive_resume_start(&NoRows, &revive(), &expected, &permit, &mut session)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[tokio::test]
async fn only_an_applied_write_is_committed() {
    use cma_core_store::retained_provider_readback::settlement::settle_retained_write;
    use cma_core_store::retained_provider_readback::settlement_rules::{staged_write, StagedWrite};
    use cma_core_store::sandbox_transactions::ApplyError;

    let conflict = || Err(ApplyError::Domain(SandboxStoreError::Conflict));
    assert!(matches!(
        staged_write::<u8, ApplyError>(Ok(Confirmed::Applied(1))),
        StagedWrite::Commit(1)
    ));
    assert!(matches!(
        staged_write::<u8, ApplyError>(Ok(Confirmed::Replayed(2))),
        StagedWrite::Abort(Ok(Confirmed::Replayed(2)))
    ));
    assert!(matches!(
        staged_write::<u8, ApplyError>(Ok(Confirmed::StaleFence)),
        StagedWrite::Abort(Ok(Confirmed::StaleFence))
    ));
    assert!(matches!(
        staged_write::<u8, ApplyError>(Ok(Confirmed::Superseded)),
        StagedWrite::Abort(Ok(Confirmed::Superseded))
    ));
    assert!(matches!(
        staged_write::<u8, ApplyError>(conflict()),
        StagedWrite::Abort(Err(ApplyError::Domain(SandboxStoreError::Conflict)))
    ));

    // The driver refuses to end a transaction that never started. No result may
    // then be reported as settled, and nothing is read back.
    for staged in [
        Ok(Confirmed::Applied(1)),
        Ok(Confirmed::Replayed(2)),
        Ok(Confirmed::StaleFence),
        Ok(Confirmed::Superseded),
        conflict(),
    ] {
        let (_, _, mut session) = unreachable_session().await;
        let settled = settle_retained_write(&NoRows, &mut session, staged, |_| {
            panic!("only an unknown commit is read back")
        })
        .await;
        assert!(matches!(settled, Err(SandboxStoreError::Unavailable(_))));
    }
}

#[test]
fn only_an_unknown_commit_is_read_back() {
    use cma_core_store::retained_provider_readback::settlement_rules::{
        settled_commit, SettledCommit,
    };
    use cma_kit_mongo::transactions::CommitResolution;

    assert!(matches!(
        settled_commit(CommitResolution::<u8>::Committed),
        SettledCommit::Applied
    ));
    assert!(matches!(
        settled_commit(CommitResolution::Unknown(1)),
        SettledCommit::ReadBack(1)
    ));
    // A retry must not send the same provider request again.
    for commit in [CommitResolution::Retry(1), CommitResolution::Failed(1)] {
        assert!(matches!(
            settled_commit(commit),
            SettledCommit::Unavailable(1)
        ));
    }
}
