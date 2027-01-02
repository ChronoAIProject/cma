use cma_sandbox_domain::lease::lease_facts;
use super::context::{operation_resource_frame, target_frame};
use cma_sandbox_domain::lease::ActiveOpLease;
use super::Confirmed;

verus! {

pub open spec fn sandbox_dispatch_result(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase, result: SandboxDispatch) -> bool {
    let timed = kind is ClaimPreparedSandbox || kind is ProvisionSandbox || kind is PauseSandbox || kind is ReviveSandbox || kind is UpdateSandboxImage;
    &&& (result is ChildResource <==> !(resource is Sandbox))
    &&& (result is ChildOperation <==> resource is Sandbox && !timed && !(kind is RetireSandbox))
    &&& (result is Retirement <==> resource is Sandbox && kind is RetireSandbox)
    &&& (result is Timed <==> resource is Sandbox && timed)
    &&& (result matches SandboxDispatch::Timed { status, effect, track_execution } ==>
        (track_execution <==> phase is Executing)
        && (kind is ClaimPreparedSandbox ==> status is Provisioning && effect is PreparedCreate)
        && (kind is ProvisionSandbox ==> status is Provisioning && effect is ColdCreate)
        && (kind is PauseSandbox ==> status is Pausing && effect is Pause)
        && (kind is ReviveSandbox ==> status is Reviving && effect is Revive)
        && (kind is UpdateSandboxImage ==> status is Rotating && effect is UpdateImage))
}

pub open spec fn dispatch_tracker_result<T>(configured: bool, observed: Option<T>, result: Result<Option<T>, Outcome>) -> bool {
    let absent_required = configured && observed is None;
    &&& (result == Err(Outcome::Superseded) <==> absent_required)
    &&& (!absent_required ==> result == Ok(observed))
}

pub open spec fn forward_race_output_result<T, Delay, Wake>(observed: ForwardRace<T, Delay, Wake>, result: Result<Result<T, PhaseBError<Delay, Wake>>, PhaseBError<Delay, Wake>>) -> bool {
    &&& (observed matches ForwardRace::Effect(Some(output)) ==> result == Ok(output))
    &&& (result == Err(PhaseBError::CustodyLost) <==> observed is CustodyLost || observed matches ForwardRace::Effect(None))
}

pub open spec fn context_identity_except_expiry(persisted: &OperationContext, expected: &OperationContext) -> bool {
    let before = lease_facts(&expected.lease);
    let after = lease_facts(&persisted.lease);
    &&& (before.0, before.1, before.2, before.3, before.4, before.6, before.7)
        == (after.0, after.1, after.2, after.3, after.4, after.6, after.7)
    &&& persisted.sandbox_id.0@ == expected.sandbox_id.0@
    &&& operation_resource_frame(&persisted.resource) == operation_resource_frame(&expected.resource)
    &&& target_frame(&persisted.quiescence_target) == target_frame(&expected.quiescence_target)
    &&& persisted.owner_epoch == expected.owner_epoch
    &&& persisted.runtime_generation == expected.runtime_generation
    &&& persisted.attempt == expected.attempt
}

pub open spec fn dispatch_context_identity_result(persisted: &OperationContext, expected: &OperationContext, result: bool) -> bool {
    result <==> context_identity_except_expiry(persisted, expected)
}

pub open spec fn dispatch_rollback_read_result(expected: &OperationContext, observed: Option<OperationContext>, result: Option<OperationContext>) -> bool {
    let exact = observed matches Some(persisted) && context_identity_except_expiry(&persisted, expected);
    &&& (result is Some <==> exact)
    &&& (exact ==> result == observed)
}

pub open spec fn dispatch_live_rollback_result(observed: OperationContext, now_ms: i64, result: Option<OperationContext>) -> bool {
    let live = lease_facts(&observed.lease).5 > now_ms;
    &&& (result is Some <==> live)
    &&& (live ==> result == Some(observed))
}

pub open spec fn dispatch_rollback_race_result<T, E>(observed: Option<Result<Option<T>, E>>, result: Result<Option<T>, E>) -> bool {
    &&& (observed matches Some(received) ==> result == received)
    &&& (observed is None ==> result == Ok(None))
}

pub open spec fn dispatch_terminal_result<C, T>(current: Option<C>, receipt: T, result: Result<(C, T), Confirmed<()>>) -> bool {
    &&& (result == Err(Confirmed::Superseded) <==> current is None)
    &&& (current matches Some(current) ==> result == Ok((current, receipt)))
}

pub open spec fn dispatch_current_lease_result(expected: &ActiveOpLease, observed: &ActiveOpLease, now_ms: Option<i64>, result: AuthorityDecision) -> bool {
    let old = lease_facts(expected);
    let new = lease_facts(observed);
    let same = (old.0, old.1, old.2, old.3, old.4, old.6, old.7) == (new.0, new.1, new.2, new.3, new.4, new.6, new.7);
    let live = now_ms matches Some(now) && now < new.5;
    &&& (result is Observe <==> same && now_ms is None)
    &&& (result is Authorize <==> same && live)
    &&& (result is Refuse <==> !same || (now_ms is Some && !live))
}

pub open spec fn dispatch_effect_route_result<S>(scope: Option<S>, result: DispatchEffectRoute<S>) -> bool {
    &&& (result is Direct <==> scope is None)
    &&& (scope matches Some(scope) ==> result == DispatchEffectRoute::Scoped(scope))
}

pub open spec fn dispatch_current_scope_result(configured: bool, ready: Option<bool>, result: DispatchCurrentScope) -> bool {
    &&& (result is Original <==> !configured)
    &&& (result is ReadReady <==> configured && ready is None)
    &&& (result is ReadTracker <==> configured && (ready matches Some(ready) && ready))
    &&& (result is Refuse <==> configured && (ready matches Some(ready) && !ready))
}

pub open spec fn dispatch_custody_wait_result(observed: CustodyWaitObservation, result: CustodyWait) -> bool {
    match observed {
        CustodyWaitObservation::Registration { present } => (result is ReadLease <==> present) && (result is Pending <==> !present),
        CustodyWaitObservation::Watch { changed } => (result is ReadLease <==> changed) && (result is Lost <==> !changed),
        CustodyWaitObservation::Lease(Some(until_ms)) => result == CustodyWait::SampleClock(until_ms),
        CustodyWaitObservation::Lease(None) => result is Lost,
        CustodyWaitObservation::Clock { until_ms, now_ms } => {
            &&& (result is Lost <==> now_ms >= until_ms)
            &&& (result is Sleep <==> now_ms < until_ms)
            &&& (result matches CustodyWait::Sleep(remaining) ==> remaining as int == super::bounded_timestamp(until_ms as int - now_ms as int))
        },
    }
}

pub open spec fn dispatch_rollback_source_result<S>(renewal: Option<S>, result: DispatchRollbackSource<S>) -> bool {
    &&& (result is Original <==> renewal is None)
    &&& (renewal matches Some(port) ==> result == DispatchRollbackSource::Read(port))
}

}
