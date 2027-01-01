use cma_operation_runner::fenced_timeout::{
    pause_cancellation_authorized, refreshed_timeout_custody, rollback_fence_cause, rollback_finality_read,
    Outcome as TimeoutOutcome, RollbackCause,
};

verus! {

pub fn check_rollback_fence_cause(observed: Confirmed<RollbackCause>) {
    let result = rollback_fence_cause(observed);
    assert(observed matches Confirmed::Replayed(cause) ==> result == Ok(cause)); // checks rollback_fence_cause_result with check_rollback_fence_cause in fenced_timeout::driver::rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication
    assert(observed matches Confirmed::Applied(cause) ==> result == Ok(cause));
    assert(result == Err(TimeoutOutcome::StaleFence) <==> observed is StaleFence);
    assert(result == Err(TimeoutOutcome::Superseded) <==> observed is Superseded);

    let refused = rollback_fence_cause(Confirmed::StaleFence);
    assert(refused == Err(TimeoutOutcome::StaleFence));
    let replayed = rollback_fence_cause(Confirmed::Replayed(RollbackCause::EffectRefused));
    assert(replayed == Ok(RollbackCause::EffectRefused));
}

pub fn check_refreshed_timeout_custody<C>(observed: Option<C>) {
    let result = refreshed_timeout_custody(observed);
    assert(observed is Some ==> result == Ok(observed->Some_0)); // checks refreshed_timeout_custody_result with check_refreshed_timeout_custody in fenced_timeout::driver::rollback_driver_stops_before_publication_without_current_proof
    assert(result == Err(TimeoutOutcome::Superseded) <==> observed is None);

    let missing = refreshed_timeout_custody::<u64>(None);
    assert(missing == Err(TimeoutOutcome::Superseded));
    let present = refreshed_timeout_custody(Some(7u64));
    assert(present == Ok(7u64));
}

pub fn check_rollback_finality_read<P>(observed: Option<P>) {
    let result = rollback_finality_read(observed);
    assert(observed is Some ==> result == Ok(observed->Some_0)); // checks rollback_finality_read_result with check_rollback_finality_read in fenced_timeout::driver::rollback_driver_stops_before_publication_without_current_proof
    assert(result == Err(TimeoutOutcome::AwaitingQuiescence) <==> observed is None);

    let missing = rollback_finality_read::<u64>(None);
    assert(missing == Err(TimeoutOutcome::AwaitingQuiescence));
    let present = rollback_finality_read(Some(19u64));
    assert(present == Ok(19u64));
}

pub fn check_retry_wake() {
    let remaining = retry_wake_ms(10, 9);
    assert(remaining == 1); // checks retry_wake_result with check_retry_wake in fenced_timeout::driver::retry_wake_and_outcome_require_the_confirmed_write
    let reached = retry_wake_ms(10, 10);
    assert(reached == 0);
    let capped = retry_wake_ms(i64::MAX, i64::MIN);
    assert(capped == i64::MAX as u64);
}

pub fn check_retry_confirmation() {
    let stale = Confirmed::<()>::StaleFence.confirms_retry();
    assert(!stale); // checks retry_is_confirmed with check_retry_confirmation in fenced_timeout::driver::retry_wake_and_outcome_require_the_confirmed_write
    let replayed = Confirmed::Replayed(()).confirms_retry();
    assert(replayed);
}

pub fn check_confirmed_timeout_outcome() {
    let stale = Confirmed::<()>::StaleFence.resolve(TimeoutOutcome::RetryScheduled);
    assert(stale == TimeoutOutcome::StaleFence); // checks confirmed_outcome with check_confirmed_timeout_outcome in fenced_timeout::driver::retry_wake_and_outcome_require_the_confirmed_write
    let replayed = Confirmed::Replayed(()).resolve(TimeoutOutcome::RolledBack);
    assert(replayed == TimeoutOutcome::RolledBack);
}

pub fn check_credential_cause_scope(context: &OperationContext)
    requires context.resource is Sandbox, lease_facts(&context.lease).1 is RemoveWorkspace,
{
    let expiry = RollbackCause::CreateCredentialExpiry.applies_to(context);
    assert(!expiry); // checks stored_cause_scope with check_credential_cause_scope in fenced_timeout::driver::rollback_evidence_keeps_epoch_phase_and_physical_finality
    let ordinary = RollbackCause::Deadline.applies_to(context);
    assert(ordinary);
}

pub fn check_observed_provider_projection(record: ProviderObjectVersion) {
    let absent = projected_provider_object(&None);
    assert(absent is None); // checks provider_projection with check_observed_provider_projection in fenced_timeout::driver::rollback_evidence_keeps_epoch_phase_and_physical_finality
    let present = Some(record);
    let observed = projected_provider_object(&present);
    assert(match (&present, observed) {
        (Some(record), Some((uid, version))) => (uid@, version@) == (record.uid@, record.resource_version@),
        _ => false,
    });
}

pub fn check_pause_cancellation_authority(context: &OperationContext, key: &str, evidence: &QuiescenceEvidence) {
    let expired = pause_cancellation_authorized(context, RollbackCause::CreateCredentialExpiry, key, evidence);
    let ordinary = pause_cancellation_authorized(context, RollbackCause::EffectRefused, key, evidence);
    let proof = quiescence_evidence_matches(context, key, evidence);
    assert(!expired && (ordinary <==> lease_facts(&context.lease).1 is PauseSandbox && proof)); // checks pause_cancellation_authority_result with check_pause_cancellation_authority in fenced_timeout::retained_pause::pause_cancellation_requires_its_kind_cause_and_evidence
}

pub fn check_raw_quiescence_evidence(context: &OperationContext, evidence: &QuiescenceEvidence)
    requires lease_facts(&context.lease).7 is Executing,
{
    let refused = quiescence_evidence_matches(context, "old-key", evidence);
    assert(!refused); // checks quiescence_evidence_result with check_raw_quiescence_evidence in fenced_timeout::driver::rollback_evidence_keeps_epoch_phase_and_physical_finality
}

}
