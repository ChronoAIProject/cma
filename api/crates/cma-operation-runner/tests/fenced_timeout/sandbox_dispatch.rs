use cma_operation_runner::fenced_timeout::{
    sandbox_dispatch_rules::*, Confirmed, OperationContext, OperationResource, Outcome,
    PhaseBError, QuiescenceTarget,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
use cma_types::SandboxId;

fn operation() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "image".into(),
            MajorOpKind::UpdateSandboxImage,
            "owner".into(),
            10,
        )
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 3,
        attempt: 1,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
    }
}

#[test]
fn sandbox_dispatch_routes_each_numbered_kind_and_phase() {
    for (kind, status, effect) in [
        (
            MajorOpKind::ClaimPreparedSandbox,
            SandboxStatus::Provisioning,
            SandboxEffect::PreparedCreate,
        ),
        (
            MajorOpKind::ProvisionSandbox,
            SandboxStatus::Provisioning,
            SandboxEffect::ColdCreate,
        ),
        (
            MajorOpKind::PauseSandbox,
            SandboxStatus::Pausing,
            SandboxEffect::Pause,
        ),
        (
            MajorOpKind::ReviveSandbox,
            SandboxStatus::Reviving,
            SandboxEffect::Revive,
        ),
        (
            MajorOpKind::UpdateSandboxImage,
            SandboxStatus::Rotating,
            SandboxEffect::UpdateImage,
        ),
    ] {
        assert_eq!(
            sandbox_dispatch(&OperationResource::Sandbox, kind, OpExecPhase::Executing),
            SandboxDispatch::Timed {
                status,
                effect,
                track_execution: true
            }
        );
        assert_eq!(
            sandbox_dispatch(
                &OperationResource::Sandbox,
                kind,
                OpExecPhase::FencingRollback
            ),
            SandboxDispatch::Timed {
                status,
                effect,
                track_execution: false
            }
        );
    }
    assert_eq!(
        sandbox_dispatch(
            &OperationResource::Sandbox,
            MajorOpKind::RetireSandbox,
            OpExecPhase::Executing
        ),
        SandboxDispatch::Retirement
    );
    assert_eq!(
        sandbox_dispatch(
            &OperationResource::Sandbox,
            MajorOpKind::StartAgent,
            OpExecPhase::Executing
        ),
        SandboxDispatch::ChildOperation
    );
    assert_eq!(
        sandbox_dispatch(
            &OperationResource::Agent("agent".into()),
            MajorOpKind::StartAgent,
            OpExecPhase::Executing
        ),
        SandboxDispatch::ChildResource
    );
}

#[test]
fn missing_tracking_and_scope_are_refused_before_publication() {
    assert_eq!(
        dispatch_tracker::<u64>(true, None),
        Err(Outcome::Superseded)
    );
    assert_eq!(dispatch_tracker::<u64>(false, None), Ok(None));
    assert_eq!(dispatch_tracker(true, Some(17u64)), Ok(Some(17)));
    assert_eq!(
        forward_race_output::<u64, u64, u64>(ForwardRace::Effect(None)),
        Err(PhaseBError::CustodyLost)
    );
    assert_eq!(
        forward_race_output::<u64, u64, u64>(ForwardRace::CustodyLost),
        Err(PhaseBError::CustodyLost)
    );
    assert_eq!(
        forward_race_output::<u64, u64, u64>(ForwardRace::Effect(Some(Ok(73)))),
        Ok(Ok(73))
    );
    assert_eq!(
        forward_race_output::<u64, u64, u64>(ForwardRace::Effect(Some(Err(PhaseBError::Fatal)))),
        Ok(Err(PhaseBError::Fatal))
    );
    assert_eq!(dispatch_rollback_race::<u64, u64>(None), Ok(None));
    assert_eq!(
        dispatch_rollback_race::<u64, u64>(Some(Ok(Some(25)))),
        Ok(Some(25))
    );
    assert_eq!(dispatch_rollback_race::<u64, u64>(Some(Err(7))), Err(7));
    assert_eq!(dispatch_terminal(Some(8u64), 13u64), Ok((8, 13)));
    assert_eq!(
        dispatch_terminal::<u64, u64>(None, 13),
        Err(Confirmed::Superseded)
    );
    assert_eq!(
        dispatch_effect_route::<u64>(None),
        DispatchEffectRoute::Direct
    );
    assert_eq!(
        dispatch_effect_route(Some(23u64)),
        DispatchEffectRoute::Scoped(23)
    );
    assert_eq!(
        dispatch_current_scope(false, None),
        DispatchCurrentScope::Original
    );
    assert_eq!(
        dispatch_current_scope(true, None),
        DispatchCurrentScope::ReadReady
    );
    assert_eq!(
        dispatch_current_scope(true, Some(false)),
        DispatchCurrentScope::Refuse
    );
    assert_eq!(
        dispatch_current_scope(true, Some(true)),
        DispatchCurrentScope::ReadTracker
    );
}

#[test]
fn rollback_read_requires_identical_context_except_expiry() {
    assert_eq!(
        dispatch_rollback_source::<u64>(None),
        DispatchRollbackSource::Original
    );
    assert_eq!(
        dispatch_rollback_source(Some(19)),
        DispatchRollbackSource::Read(19)
    );
    let mut expected = operation();
    expected.lease.phase = OpExecPhase::FencingRollback;
    let mut renewed = expected.clone();
    renewed.lease.lease_until_ms += 7;
    let mut shortened = expected.clone();
    shortened.lease.lease_until_ms -= 7;
    assert!(dispatch_context_identity(&renewed, &expected));
    assert!(dispatch_context_identity(&shortened, &expected));
    assert_eq!(
        dispatch_rollback_read(&expected, Some(renewed.clone())),
        Some(renewed.clone())
    );
    assert_eq!(
        dispatch_rollback_read(&expected, Some(shortened.clone())),
        Some(shortened)
    );
    let until = renewed.lease.lease_until_ms;
    assert_eq!(
        dispatch_live_rollback(renewed.clone(), until - 1),
        Some(renewed.clone())
    );
    assert_eq!(dispatch_live_rollback(renewed.clone(), until), None);
    assert_eq!(
        dispatch_current_lease(&expected.lease, &renewed.lease, None),
        AuthorityDecision::Observe
    );
    assert_eq!(
        dispatch_current_lease(&expected.lease, &renewed.lease, Some(until - 1)),
        AuthorityDecision::Authorize
    );
    assert_eq!(
        dispatch_current_lease(&expected.lease, &renewed.lease, Some(until)),
        AuthorityDecision::Refuse
    );
    let mut owner = renewed.clone();
    owner.lease = owner.lease.take_over("other".into(), 10).unwrap();
    let mut epoch = renewed.clone();
    epoch.owner_epoch += 1;
    let mut generation = renewed.clone();
    generation.runtime_generation += 1;
    let mut attempt = renewed.clone();
    attempt.attempt += 1;
    let mut phase = renewed.clone();
    phase.lease.phase = OpExecPhase::Executing;
    let mut deadline = renewed.clone();
    deadline.lease.deadline_at_ms += 1;
    let mut target = renewed.clone();
    target.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "other".into(),
        home_identity: "home".into(),
    };
    for changed in [owner, epoch, generation, attempt, phase, deadline, target] {
        assert!(!dispatch_context_identity(&changed, &expected));
        assert_eq!(dispatch_rollback_read(&expected, Some(changed)), None);
    }
    assert_eq!(dispatch_rollback_read(&expected, None), None);
}

#[test]
fn custody_wait_uses_strict_expiry_and_stops_on_closed_watch() {
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Registration { present: false }),
        CustodyWait::Pending
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Registration { present: true }),
        CustodyWait::ReadLease
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Lease(None)),
        CustodyWait::Lost
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Lease(Some(11))),
        CustodyWait::SampleClock(11)
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Clock {
            until_ms: 11,
            now_ms: 11
        }),
        CustodyWait::Lost
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Clock {
            until_ms: 11,
            now_ms: 10
        }),
        CustodyWait::Sleep(1)
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Watch { changed: false }),
        CustodyWait::Lost
    );
    assert_eq!(
        dispatch_custody_wait(CustodyWaitObservation::Watch { changed: true }),
        CustodyWait::ReadLease
    );
}
