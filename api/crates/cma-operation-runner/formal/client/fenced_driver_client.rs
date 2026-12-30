use cma_operation_runner::fenced_timeout::{
    startup_notice_action, startup_purge_action, startup_receipt_to_attach, startup_receipt_to_record,
    Outcome as TimeoutOutcome, StartupNoticeAction, StartupPurgeAction,
};

verus! {

pub fn check_startup_notice_action(confirmation: Confirmed<()>) {
    let first = startup_notice_action(Confirmed::Applied(()));
    let replay = startup_notice_action(Confirmed::Replayed(()));
    let stale = startup_notice_action(Confirmed::StaleFence);
    let superseded = startup_notice_action(Confirmed::Superseded);
    let action = startup_notice_action(confirmation);
    let ghost disposition = match confirmation {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => action is WaitForOpen,
        Confirmed::StaleFence => action is StaleFence,
        Confirmed::Superseded => action is Superseded,
    };
    assert(first is WaitForOpen && replay is WaitForOpen);
    assert(superseded is Superseded);
    assert(stale is StaleFence && disposition); // checks startup_notice_action_result with check_startup_notice_action in fenced_timeout::driver::startup_notice_confirmation_preserves_custody_and_stops_polling
}

pub fn check_startup_purge_action<P>(observed: Option<Confirmed<P>>) {
    let missing = startup_purge_action::<u64>(None);
    let applied = startup_purge_action(Some(Confirmed::Applied(13u64)));
    let replayed = startup_purge_action(Some(Confirmed::Replayed(21u64)));
    let stale = startup_purge_action::<u64>(Some(Confirmed::StaleFence));
    let superseded = startup_purge_action::<u64>(Some(Confirmed::Superseded));
    let ghost received = observed;
    let action = startup_purge_action(observed);
    let ghost planned = action;
    let ghost original = match planned {
        StartupPurgeAction::UseProof(proof) => received == Some(Confirmed::Applied(proof)) || received == Some(Confirmed::Replayed(proof)),
        _ => true,
    };
    let ghost waits = planned is WaitForProof <==> received is None;
    let ghost displaced = planned is Superseded <==> received == Some(Confirmed::Superseded);
    let ghost fenced = planned is StaleFence <==> received == Some(Confirmed::StaleFence);
    assert(missing is WaitForProof && applied == StartupPurgeAction::UseProof(13u64));
    assert(replayed == StartupPurgeAction::UseProof(21u64) && superseded is Superseded);
    assert(stale is StaleFence && fenced && displaced && waits && original); // checks startup_purge_action_result with check_startup_purge_action in fenced_timeout::driver::startup_purge_preserves_exact_proof_and_refusal
}

pub fn check_startup_receipt_recording<T>(receipt: T, confirmation: Confirmed<()>) {
    let applied = startup_receipt_to_record(13u64, Confirmed::Applied(()));
    let replayed = startup_receipt_to_record(21u64, Confirmed::Replayed(()));
    let stale = startup_receipt_to_record(34u64, Confirmed::StaleFence);
    let displaced = startup_receipt_to_record(55u64, Confirmed::Superseded);
    let ghost original = receipt;
    let actual = startup_receipt_to_record(receipt, confirmation);
    let ghost durable = actual is Some <==> (confirmation is Applied || confirmation is Replayed);
    let ghost unchanged = actual is Some ==> actual == Some(original);
    assert(applied == Some(13u64) && replayed == Some(21u64) && displaced is None);
    assert(stale is None && durable && unchanged); // checks startup_receipt_recording with check_startup_receipt_recording in fenced_timeout::driver::startup_records_only_the_original_confirmed_ready_receipt
}

pub fn check_startup_attachment<T>(receipt: &T, scope_current: bool, outcome: TimeoutOutcome) {
    let attached = startup_receipt_to_attach(receipt, true, TimeoutOutcome::Published);
    let displaced = startup_receipt_to_attach(receipt, false, TimeoutOutcome::Published);
    let retry = startup_receipt_to_attach(receipt, true, TimeoutOutcome::RetryScheduled);
    let actual = startup_receipt_to_attach(receipt, scope_current, outcome);
    let ghost literal = attached == Some(receipt) && displaced is None && retry is None;
    let ghost current_publication = actual is Some <==> (scope_current && outcome is Published);
    let ghost original = actual is Some ==> actual == Some(receipt);
    assert(literal && current_publication && original); // checks startup_attachment_result with check_startup_attachment in fenced_timeout::driver::startup_attaches_only_the_original_published_receipt_under_current_scope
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

pub fn check_raw_quiescence_evidence(context: &OperationContext, evidence: &QuiescenceEvidence)
    requires lease_facts(&context.lease).7 is Executing,
{
    let refused = quiescence_evidence_matches(context, "old-key", evidence);
    assert(!refused); // checks quiescence_evidence_result with check_raw_quiescence_evidence in fenced_timeout::driver::rollback_evidence_keeps_epoch_phase_and_physical_finality
}

}
