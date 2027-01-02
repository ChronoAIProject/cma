use cma_operation_runner::fenced_timeout::{
    sandbox_dispatch_rules::*, Confirmed, OperationContext, OperationResource, Outcome, PhaseBError,
};
use cma_sandbox_domain::{lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_dispatch(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase) {
    let route = sandbox_dispatch(resource, kind, phase);
    let image = sandbox_dispatch(&OperationResource::Sandbox, MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing);
    let rollback = sandbox_dispatch(&OperationResource::Sandbox, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
    let retire = sandbox_dispatch(&OperationResource::Sandbox, MajorOpKind::RetireSandbox, OpExecPhase::FencingRollback);
    let child = sandbox_dispatch(&OperationResource::Sandbox, MajorOpKind::RemoveWorkspace, OpExecPhase::Executing);
    let ghost exact = image == (SandboxDispatch::Timed { status: SandboxStatus::Rotating, effect: SandboxEffect::UpdateImage, track_execution: true })
        && rollback == (SandboxDispatch::Timed { status: SandboxStatus::Pausing, effect: SandboxEffect::Pause, track_execution: false })
        && retire is Retirement && child is ChildOperation
        && (route is ChildResource <==> !(resource is Sandbox))
        && (route matches SandboxDispatch::Timed { status, effect, track_execution } ==> (track_execution <==> phase is Executing)
            && (kind is ClaimPreparedSandbox ==> status is Provisioning && effect is PreparedCreate)
            && (kind is ProvisionSandbox ==> status is Provisioning && effect is ColdCreate)
            && (kind is PauseSandbox ==> status is Pausing && effect is Pause)
            && (kind is ReviveSandbox ==> status is Reviving && effect is Revive)
            && (kind is UpdateSandboxImage ==> status is Rotating && effect is UpdateImage));
    assert(exact); // checks sandbox_dispatch_result with sandbox_dispatch_client::check_sandbox_dispatch in fenced_timeout::sandbox_dispatch::sandbox_dispatch_routes_each_numbered_kind_and_phase
}

pub fn check_dispatch_tracker<T>(configured: bool, observation: Option<T>) {
    let selected = dispatch_tracker(configured, observation);
    let required = dispatch_tracker::<u64>(true, None);
    let disabled = dispatch_tracker::<u64>(false, None);
    let present = dispatch_tracker(true, Some(17u64));
    let ghost exact = required == Err(Outcome::Superseded) && disabled == Ok(None) && present == Ok(Some(17u64))
        && (selected == Err(Outcome::Superseded) <==> configured && observation is None)
        && (!(configured && observation is None) ==> selected == Ok(observation));
    assert(exact); // checks dispatch_tracker_result with sandbox_dispatch_client::check_dispatch_tracker in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_forward_race_output<T, D, W>(observed: ForwardRace<T, D, W>) {
    let ghost observation = observed;
    let selected = forward_race_output(observed);
    let missing = forward_race_output::<u64,u64,u64>(ForwardRace::Effect(None));
    let lost = forward_race_output::<u64,u64,u64>(ForwardRace::CustodyLost);
    let ready = forward_race_output::<u64,u64,u64>(ForwardRace::Effect(Some(Ok(73))));
    let ghost exact = missing == Err(PhaseBError::CustodyLost) && lost == Err(PhaseBError::CustodyLost)
        && ready == Ok(Ok(73u64)) && (observation matches ForwardRace::Effect(Some(output)) ==> selected == Ok(output));
    assert(exact); // checks forward_race_output_result with sandbox_dispatch_client::check_forward_race_output in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_dispatch_context_identity(expected: &OperationContext, persisted: &OperationContext) {
    let same = dispatch_context_identity(persisted, expected);
    let original = dispatch_context_identity(expected, expected);
    let ghost old = lease_facts(&expected.lease);
    let ghost new = lease_facts(&persisted.lease);
    let ghost claim_exact = expected.owner_epoch == persisted.owner_epoch && expected.runtime_generation == persisted.runtime_generation
        && expected.attempt == persisted.attempt && expected.sandbox_id.0@ == persisted.sandbox_id.0@
        && (old.0, old.1, old.2, old.3, old.4, old.6, old.7) == (new.0, new.1, new.2, new.3, new.4, new.6, new.7);
    let ghost exact = original && (same ==> claim_exact)
        && (same && expected.resource is Sandbox ==> persisted.resource is Sandbox)
        && (same && expected.quiescence_target is RetainedRuntime ==> persisted.quiescence_target is RetainedRuntime);
    assert(exact); // checks dispatch_context_identity_result with sandbox_dispatch_client::check_dispatch_context_identity in fenced_timeout::sandbox_dispatch::rollback_read_requires_identical_context_except_expiry
}

pub fn check_dispatch_rollback_read(expected: &OperationContext, observed: Option<OperationContext>) {
    let selected = dispatch_rollback_read(expected, observed);
    let missing = dispatch_rollback_read(expected, None);
    let ghost exact = missing is None
        && (selected is Some ==> observed == selected && selected->Some_0.owner_epoch == expected.owner_epoch
            && selected->Some_0.runtime_generation == expected.runtime_generation && selected->Some_0.attempt == expected.attempt)
        && (observed is Some ==> (observed->Some_0.owner_epoch != expected.owner_epoch ==> selected is None));
    assert(exact); // checks dispatch_rollback_read_result with sandbox_dispatch_client::check_dispatch_rollback_read in fenced_timeout::sandbox_dispatch::rollback_read_requires_identical_context_except_expiry
}

pub fn check_dispatch_live_rollback(observed: OperationContext, now_ms: i64) {
    let selected = dispatch_live_rollback(observed, now_ms);
    let ghost expiry = lease_facts(&observed.lease).5;
    let ghost exact = (selected is Some <==> now_ms < expiry)
        && (now_ms == expiry ==> selected is None)
        && (selected is Some ==> selected == Some(observed));
    assert(exact); // checks dispatch_live_rollback_result with sandbox_dispatch_client::check_dispatch_live_rollback in fenced_timeout::sandbox_dispatch::rollback_read_requires_identical_context_except_expiry
}

pub fn check_dispatch_rollback_race<T,E>(observed: Option<Result<Option<T>,E>>) {
    let selected = dispatch_rollback_race(observed);
    let missing = dispatch_rollback_race::<u64,u64>(None);
    let ready = dispatch_rollback_race::<u64,u64>(Some(Ok(Some(25))));
    let failure = dispatch_rollback_race::<u64,u64>(Some(Err(7)));
    let ghost exact = missing == Ok(None) && ready == Ok(Some(25u64)) && failure == Err(7u64)
        && (observed is Some ==> selected == observed->Some_0) && (observed is None ==> selected == Ok(None));
    assert(exact); // checks dispatch_rollback_race_result with sandbox_dispatch_client::check_dispatch_rollback_race in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_dispatch_terminal<C,T>(current: Option<C>, receipt:T) {
    let selected = dispatch_terminal(current, receipt);
    let valid = dispatch_terminal(Some(8u64), 13u64);
    let stale = dispatch_terminal::<u64,u64>(None, 13u64);
    let ghost exact = valid == Ok((8u64,13u64)) && stale == Err(Confirmed::Superseded)
        && (selected is Ok <==> current is Some) && (current is Some ==> selected == Ok((current->Some_0,receipt)));
    assert(exact); // checks dispatch_terminal_result with sandbox_dispatch_client::check_dispatch_terminal in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_dispatch_current_lease(expected: &ActiveOpLease, observed: &ActiveOpLease) {
    let initial = dispatch_current_lease(expected, expected, None);
    let equal = dispatch_current_lease(expected, expected, Some(expected.observe().until_ms));
    let now = dispatch_current_lease(expected, observed, None);
    let ghost old = lease_facts(expected);
    let ghost new = lease_facts(observed);
    let ghost same = (old.0,old.1,old.2,old.3,old.4,old.6,old.7)==(new.0,new.1,new.2,new.3,new.4,new.6,new.7);
    let ghost exact = initial is Observe && equal is Refuse && (now is Observe <==> same);
    assert(exact); // checks dispatch_current_lease_result with sandbox_dispatch_client::check_dispatch_current_lease in fenced_timeout::sandbox_dispatch::rollback_read_requires_identical_context_except_expiry
}

pub fn check_dispatch_effect_route<S>(scope: Option<S>) {
    let selected = dispatch_effect_route(scope);
    let direct = dispatch_effect_route::<u64>(None);
    let scoped = dispatch_effect_route(Some(23u64));
    let ghost exact = direct is Direct && scoped == DispatchEffectRoute::Scoped(23u64)
        && (selected is Direct <==> scope is None)
        && (scope is Some ==> selected == DispatchEffectRoute::Scoped(scope->Some_0));
    assert(exact); // checks dispatch_effect_route_result with sandbox_dispatch_client::check_dispatch_effect_route in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_dispatch_current_scope(configured: bool, ready: Option<bool>) {
    let selected = dispatch_current_scope(configured, ready);
    let direct = dispatch_current_scope(false,None);
    let missing = dispatch_current_scope(true,None);
    let refused = dispatch_current_scope(true,Some(false));
    let live = dispatch_current_scope(true,Some(true));
    let ghost exact = direct is Original && missing is ReadReady && refused is Refuse && live is ReadTracker
        && (selected is Original <==> !configured)
        && (selected is Refuse <==> configured && ready == Some(false));
    assert(exact); // checks dispatch_current_scope_result with sandbox_dispatch_client::check_dispatch_current_scope in fenced_timeout::sandbox_dispatch::missing_tracking_and_scope_are_refused_before_publication
}

pub fn check_dispatch_custody_wait(observed: CustodyWaitObservation) {
    let selected = dispatch_custody_wait(observed);
    let absent = dispatch_custody_wait(CustodyWaitObservation::Registration { present:false });
    let missing = dispatch_custody_wait(CustodyWaitObservation::Lease(None));
    let expired = dispatch_custody_wait(CustodyWaitObservation::Clock { until_ms:11, now_ms:11 });
    let live = dispatch_custody_wait(CustodyWaitObservation::Clock { until_ms:11, now_ms:10 });
    let closed = dispatch_custody_wait(CustodyWaitObservation::Watch { changed:false });
    let changed = dispatch_custody_wait(CustodyWaitObservation::Watch { changed:true });
    let ghost exact = absent is Pending && missing is Lost && expired is Lost && live == CustodyWait::Sleep(1)
        && closed is Lost && changed is ReadLease
        && (observed matches CustodyWaitObservation::Lease(Some(until)) ==> selected == CustodyWait::SampleClock(until));
    assert(exact); // checks dispatch_custody_wait_result with sandbox_dispatch_client::check_dispatch_custody_wait in fenced_timeout::sandbox_dispatch::custody_wait_uses_strict_expiry_and_stops_on_closed_watch
}

pub fn check_dispatch_rollback_source<S>(renewal: Option<S>) {
    let result = dispatch_rollback_source(renewal);
    let local = dispatch_rollback_source::<u64>(None);
    let configured = dispatch_rollback_source(Some(19u64));
    let ghost exact = local is Original && configured == DispatchRollbackSource::Read(19u64)
        && (result is Original <==> renewal is None)
        && (renewal is Some ==> result == DispatchRollbackSource::Read(renewal->Some_0));
    assert(exact); // checks dispatch_rollback_source_result with sandbox_dispatch_client::check_dispatch_rollback_source in fenced_timeout::sandbox_dispatch::rollback_read_requires_identical_context_except_expiry
}

}
