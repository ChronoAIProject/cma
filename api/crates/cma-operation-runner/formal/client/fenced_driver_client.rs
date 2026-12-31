use cma_operation_runner::fenced_timeout::{
    outcome_refuses_custody, refreshed_timeout_custody, require_startup_open_material,
    require_startup_open_pin,
    rollback_fence_cause, rollback_finality_read,
    startup_agent_slot, startup_confirm_rollback_cause, startup_fence_allows_effect,
    startup_lease_phase, startup_notice_action,
    startup_open_origin, startup_read_completion, startup_retained_rollback, startup_rollback_admission,
    startup_rollback_custody_refusal, startup_rollback_failure_evidence, startup_rollback_lease_in_scope,
    startup_write_witness,
    startup_purge_action, startup_purge_custody,
    startup_purge_reservation, startup_readback_confirmation, startup_retry_within_deadline,
    startup_snapshot_action,
    startup_store_context_matches, startup_store_owner_matches,
    startup_worktree_rollback_evidence,
    QuiescenceTarget as StartupSlotTarget,
    startup_worktree_rollback_scope, startup_write_completion,
    startup_receipt_to_attach, startup_receipt_to_record, Outcome as TimeoutOutcome,
    Confirmed as StartupReadbackConfirmed, RollbackCause, StartupNoticeAction, StartupOpenMaterialRefusal,
    StartupLeaseTiming, StartupOpenOrigin, StartupOpenPinRefusal, StartupPurgeAction,
    StartupPurgeCustody, StartupPurgeReservation, StartupSnapshotAction, StartupTransactionOutcome,
    StartupReadCompletion, StartupRollbackAdmission, StartupRollbackFailureEvidence, StartupWriteCompletion,
};
use cma_operation_runner::fenced_timeout::startup_open::{
    startup_checkout_detail_offset, startup_open_action, startup_open_after_hydration,
    startup_open_continuation, startup_open_payload, StartupOpenAction, StartupOpenContinuation,
    StartupOpenFailure, StartupOpenHydration, StartupOpenPayload,
};
use cma_operation_runner::fenced_timeout::{PhaseBError as StartupPhaseError, StartupOpenRoute};
use cma_operation_runner::ownership::OwnerIdentity as StartupStoreOwnerIdentity;
use cma_operation_runner::fenced_timeout::{
    startup_attempt_completion, startup_ready_confirmation, StartupAttemptCompletion,
    startup_deadline_guard, StartupDeadlineGuard,
    startup_owner_write_confirmation, StartupOwnerWrite,
    startup_open_pin_fields, StartupOpenPinFields,
    startup_retry_admission, startup_retry_attempt, StartupReadyAction, StartupReadyRefusal,
    StartupRetryAdmission,
};

use cma_sandbox_domain::lease::{LeaseObservation as StartupLeaseObservation, OpExecPhase as StartupRollbackPhase};
use cma_kit_mongo::transactions::CommitResolution as StartupCommitResolution;

verus! {

pub fn check_startup_open_after_hydration(first_reply: Result<u8, u8>, hydrated: Result<(), u8>) {
    let decision = startup_open_after_hydration(first_reply, hydrated);
    let retry = startup_open_after_hydration(Err::<u8, u8>(7), Ok::<(), u8>(()));
    let refused = startup_open_after_hydration(Err::<u8, u8>(7), Err::<(), u8>(9));
    let ghost exact_refusal = hydrated is Err ==>
        decision == StartupOpenHydration::Return(first_reply);
    assert(exact_refusal && refused == StartupOpenHydration::Return(Err(7u8))); // checks startup_open_after_hydration_result with check_startup_open_after_hydration in fenced_timeout::driver::startup_open_retries_only_after_successful_hydration
    assert(hydrated is Ok ==> decision == StartupOpenHydration::Retry(first_reply));
    assert(retry == StartupOpenHydration::Retry(Err(7u8)));
}

pub fn check_startup_open_continuation(route: StartupOpenRoute, reply: Option<u8>) {
    let actual = startup_open_continuation(route, reply);
    let notice = startup_open_continuation(StartupOpenRoute::InspectWithNotice, None::<u8>);
    let fallback = startup_open_continuation(StartupOpenRoute::TryDirect, None::<u8>);
    let direct = startup_open_continuation(StartupOpenRoute::TryDirect, Some(7u8));
    let ghost must_poll = reply is None && route is InspectWithNotice ==>
        actual == StartupOpenContinuation::Inspect { poll_notice: true };
    let ghost eligible_notice = notice == StartupOpenContinuation::Inspect { poll_notice: true };
    assert(must_poll && eligible_notice); // checks startup_open_continuation_result with check_startup_open_continuation in fenced_timeout::driver::startup_open_continues_without_repeating_a_direct_reply
    assert(reply matches Some(original) ==> actual == StartupOpenContinuation::UseDirect(original));
    assert(reply is None && !(route is InspectWithNotice) ==>
        actual == StartupOpenContinuation::Inspect { poll_notice: false });
    assert(fallback == StartupOpenContinuation::Inspect { poll_notice: false });
    assert(direct == StartupOpenContinuation::UseDirect(7u8));
}

pub fn check_startup_open_payload(payload: Option<u8>, skills: Option<u8>) {
    let result = startup_open_payload(payload, skills);
    let rebuild = startup_open_payload(None::<u8>, Some(9u8));
    let replay = startup_open_payload(Some(7u8), Some(9u8));
    let resolve = startup_open_payload(None::<u8>, None::<u8>);
    let ghost exact_build = payload is None ==> result == StartupOpenPayload::Build(skills);
    assert(exact_build && rebuild == StartupOpenPayload::Build(Some(9u8))); // checks startup_open_payload_result with check_startup_open_payload in fenced_timeout::driver::startup_open_replays_payload_before_resolving_skills
    assert(payload matches Some(pinned) ==> result == StartupOpenPayload::Replay(pinned));
    assert(replay == StartupOpenPayload::Replay(7u8));
    assert(resolve == StartupOpenPayload::Build(None));
}

pub fn check_startup_checkout_detail(rejected: &[u8]) {
    let actual = startup_checkout_detail_offset(rejected);
    let ghost prefix = b"agent_worktree_checkout_retained: "@;
    let no_detail = startup_checkout_detail_offset(b"agent_worktree_checkout_retained: ");
    let short = startup_checkout_detail_offset(b"agent_worktree_checkout_retained:");
    let ghost exact = actual matches Some(offset) ==> offset == prefix.len();
    assert(exact && no_detail == Some(34)); // checks startup_checkout_detail_result with check_startup_checkout_detail in fenced_timeout::driver::startup_checkout_retains_the_exact_suffix
    assert(actual is Some <==> rejected@.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] rejected@[i] == prefix[i]));
    assert(short is None);
}

pub fn check_startup_open_action(observed: Result<u8, StartupOpenFailure<u8, u8, u8, u8, u8>>) {
    let ghost original = observed;
    let action = startup_open_action(observed);
    let ghost stale = original is Err && original->Err_0 is StaleFence ==>
        action == StartupOpenAction::Stop(Ok(TimeoutOutcome::StaleFence), StartupPhaseError::CustodyLost);
    assert(stale); // checks startup_open_action_result with check_startup_open_action in fenced_timeout::driver::startup_open_preserves_each_receipt_and_refusal
    assert(original matches Err(StartupOpenFailure::Write(error)) ==>
        action == StartupOpenAction::Stop(Err(error), StartupPhaseError::CustodyLost));
    assert(original matches Err(StartupOpenFailure::Skill(evidence)) ==>
        action == StartupOpenAction::RecordSkill(evidence, StartupPhaseError::Fatal));
    assert(original matches Err(StartupOpenFailure::Worktree(evidence)) ==>
        action == StartupOpenAction::RecordWorktree(evidence, StartupPhaseError::Fatal));
    let ready = startup_open_action(Ok::<u8, StartupOpenFailure<u8, u8, u8, u8, u8>>(7));
    let failed = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::Effect(StartupPhaseError::RetryAfter(9))));
    let held = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::StartupHold));
    let replaced = startup_open_action(Err::<u8, _>(StartupOpenFailure::<u8, u8, u8, u8, u8>::Superseded));
    assert(ready == StartupOpenAction::Return(Ok(7)));
    assert(failed == StartupOpenAction::Return(Err(StartupPhaseError::RetryAfter(9))));
    assert(held == StartupOpenAction::RecordHold);
    assert(replaced == StartupOpenAction::Stop(Ok(TimeoutOutcome::Superseded), StartupPhaseError::CustodyLost));
}

pub fn check_outcome_custody_refusal(outcome: TimeoutOutcome) {
    let refused = outcome_refuses_custody(outcome);
    let stale = outcome_refuses_custody(TimeoutOutcome::StaleFence);
    let superseded = outcome_refuses_custody(TimeoutOutcome::Superseded);
    let rolled_back = outcome_refuses_custody(TimeoutOutcome::RolledBack);
    let ghost accountable = outcome is Published || outcome is RolledBack
        || outcome is RetryScheduled || outcome is AwaitingQuiescence;
    assert(stale && superseded && !rolled_back && (accountable <==> !refused)); // checks outcome_custody_refusal with check_outcome_custody_refusal in fenced_timeout::driver::only_custody_refusals_return_idle
}

pub fn check_startup_attempt_completion<S>(stop: Option<S>, outcome: TimeoutOutcome) {
    let ghost original = stop;
    let result = startup_attempt_completion(stop, outcome);
    let ghost actual = result;
    let stopped = startup_attempt_completion(Some(21u8), TimeoutOutcome::Published);
    let published = startup_attempt_completion(None::<u8>, TimeoutOutcome::Published);
    let ghost exact = (original matches Some(recorded) ==> actual == StartupAttemptCompletion::Stopped(recorded))
        && (original is None ==> actual == StartupAttemptCompletion::Finish(outcome));
    assert(exact && stopped == StartupAttemptCompletion::Stopped(21u8) && published == StartupAttemptCompletion::Finish(TimeoutOutcome::Published)); // checks startup_attempt_completion_result with check_startup_attempt_completion in fenced_timeout::driver::startup_stop_takes_precedence_over_ready_attachment
}

pub fn check_startup_ready_confirmation(action: StartupReadyAction) {
    let outcome = startup_ready_confirmation(action);
    let applied = startup_ready_confirmation(StartupReadyAction::ActivateThenNotify);
    let replayed = startup_ready_confirmation(StartupReadyAction::Activate);
    let stale = startup_ready_confirmation(StartupReadyAction::StaleFence);
    let replaced = startup_ready_confirmation(StartupReadyAction::Superseded);
    let aborted = startup_ready_confirmation(StartupReadyAction::ReportAborted);
    let unresolved = startup_ready_confirmation(StartupReadyAction::ReportUnresolved);
    let ghost writes = applied == Ok(StartupReadbackConfirmed::Applied(()))
        && replayed == Ok(StartupReadbackConfirmed::Replayed(()));
    let ghost refusals = stale == Ok(StartupReadbackConfirmed::StaleFence)
        && replaced == Ok(StartupReadbackConfirmed::Superseded)
        && aborted == Err(StartupReadyRefusal::Aborted)
        && unresolved == Err(StartupReadyRefusal::Unresolved);
    let ghost original = (outcome == Ok(StartupReadbackConfirmed::Applied(()))) <==> action is ActivateThenNotify;
    assert(writes && refusals && original); // checks startup_ready_confirmation_result with check_startup_ready_confirmation in fenced_timeout::driver::startup_ready_confirmation_preserves_first_commit_and_replay
}

pub fn check_startup_read_completion<T, E>(attempt: StartupTransactionOutcome<T, E>) {
    let ghost original = attempt;
    let result = startup_read_completion(attempt);
    let ghost observed = result;
    let present = startup_read_completion(StartupTransactionOutcome::<_, u8>::Settled(Some(31u8)));
    let absent = startup_read_completion(StartupTransactionOutcome::<Option<u8>, u8>::Settled(None));
    let lost = startup_read_completion(StartupTransactionOutcome::Unknown(Some(31u8), 17u8));
    let exhausted = startup_read_completion::<Option<u8>, u8>(StartupTransactionOutcome::Exhausted(23u8));
    let deadline = startup_read_completion::<Option<u8>, u8>(StartupTransactionOutcome::Deadline);
    let ghost exact_error = observed matches StartupReadCompletion::DriverError(error) ==>
        (original matches StartupTransactionOutcome::Unknown(_, saved) && error == saved)
        || (original matches StartupTransactionOutcome::Exhausted(saved) && error == saved);
    let ghost examples = present == StartupReadCompletion::Settled(Some(31u8))
        && absent == StartupReadCompletion::Settled(None)
        && lost == StartupReadCompletion::DriverError(17u8)
        && exhausted == StartupReadCompletion::DriverError(23u8) && deadline is Deadline;
    assert(exact_error && examples); // checks startup_read_completion_result with check_startup_read_completion in fenced_timeout::driver::startup_rollback_lease_requires_settlement_and_current_scope
}

pub fn check_startup_rollback_lease_in_scope<L>(lease: L, scope_current: bool) {
    let ghost original = lease;
    let result = startup_rollback_lease_in_scope(lease, scope_current);
    let ghost observed = result;
    let live = startup_rollback_lease_in_scope(31u8, true);
    let lost = startup_rollback_lease_in_scope(31u8, false);
    let ghost exact = (observed is Some <==> scope_current)
        && (observed is Some ==> observed == Some(original));
    assert(exact && live == Some(31u8) && lost is None); // checks startup_rollback_lease_in_scope_result with check_startup_rollback_lease_in_scope in fenced_timeout::driver::startup_rollback_lease_requires_settlement_and_current_scope
}

pub fn check_startup_rollback_custody_refusal(observed: StartupReadbackConfirmed<()>) {
    let refused = startup_rollback_custody_refusal(observed);
    let stale = startup_rollback_custody_refusal(StartupReadbackConfirmed::StaleFence);
    let replaced = startup_rollback_custody_refusal(StartupReadbackConfirmed::Superseded);
    let replayed = startup_rollback_custody_refusal(StartupReadbackConfirmed::Replayed(()));
    let ghost allowed = refused is None <==> observed is Applied || observed is Replayed;
    assert(allowed && stale == Some(StartupReadbackConfirmed::StaleFence) && replaced == Some(StartupReadbackConfirmed::Superseded) && replayed is None); // checks startup_rollback_custody_refusal_result with check_startup_rollback_custody_refusal in fenced_timeout::driver::startup_retained_rollback_preserves_scope_and_custody
}

pub fn check_startup_fence_allows_effect(observed: StartupReadbackConfirmed<()>) {
    let allowed = startup_fence_allows_effect(observed);
    let applied = startup_fence_allows_effect(StartupReadbackConfirmed::Applied(()));
    let replayed = startup_fence_allows_effect(StartupReadbackConfirmed::Replayed(()));
    assert(applied && !replayed && (allowed <==> observed is Applied)); // checks startup_fence_allows_effect_result with check_startup_fence_allows_effect in fenced_timeout::driver::startup_fence_allows_only_applied_effects
}

pub fn check_startup_retained_rollback(previous: RollbackCause, scope_current: bool) {
    let action = startup_retained_rollback(previous, scope_current);
    let confirmed = startup_retained_rollback(RollbackCause::EffectRefused, true);
    let replaced = startup_retained_rollback(RollbackCause::Deadline, false);
    let ghost exact = (action.1 <==> scope_current) && (action.1 ==> action.0 == StartupReadbackConfirmed::Applied(previous));
    assert(exact && confirmed == (StartupReadbackConfirmed::Applied(RollbackCause::EffectRefused), true) && replaced == (StartupReadbackConfirmed::Superseded, false)); // checks startup_retained_rollback_result with check_startup_retained_rollback in fenced_timeout::driver::startup_retained_rollback_preserves_scope_and_custody
}

pub fn check_startup_rollback_failure_evidence<W, S>(worktree: Option<W>, skill: Option<S>) {
    let ghost observed = worktree;
    let selected = startup_rollback_failure_evidence(worktree, skill);
    let ghost evidence = selected;
    let both = startup_rollback_failure_evidence(Some(31u8), Some(61u8));
    let skill_only = startup_rollback_failure_evidence(None::<u8>, Some(61u8));
    let empty = startup_rollback_failure_evidence(None::<u8>, None::<u8>);
    let ghost exact = evidence matches StartupRollbackFailureEvidence::Worktree(refusal) ==> observed == Some(refusal);
    assert(exact && both == StartupRollbackFailureEvidence::Worktree(31u8) && skill_only == StartupRollbackFailureEvidence::Skill(61u8) && empty is None); // checks startup_rollback_failure_evidence_result with check_startup_rollback_failure_evidence in fenced_timeout::driver::startup_rollback_keeps_the_first_failure_evidence
}

pub fn check_startup_rollback_admission(requested: Option<RollbackCause>) {
    let plan = startup_rollback_admission(requested);
    let deadline = startup_rollback_admission(Some(RollbackCause::Deadline));
    let refused = startup_rollback_admission(Some(RollbackCause::EffectRefused));
    let conflict = startup_rollback_admission(Some(RollbackCause::CreateCredentialExpiry));
    let missing = startup_rollback_admission(None);
    let ghost exact_timing = (deadline matches StartupRollbackAdmission::Write { cause, timing, retain_failure_evidence }
        && cause is Deadline && timing is ExecutionExpired && !retain_failure_evidence)
        && (refused matches StartupRollbackAdmission::Write { cause, timing, retain_failure_evidence }
        && cause is EffectRefused && timing is Executing && retain_failure_evidence)
        && (plan matches StartupRollbackAdmission::Write { cause, .. } ==> requested == Some(cause));
    assert(exact_timing && conflict is Conflict && missing is Superseded); // checks startup_rollback_admission_result with check_startup_rollback_admission in fenced_timeout::driver::startup_rollback_admission_keeps_exact_timing_and_refusals
}

pub fn check_startup_lease_phase(timing: StartupLeaseTiming) {
    let phase = startup_lease_phase(timing);
    let expired = startup_lease_phase(StartupLeaseTiming::ExecutionExpired);
    let rollback = startup_lease_phase(StartupLeaseTiming::RollingBack);
    assert(expired is Executing && rollback is FencingRollback && (phase is FencingRollback <==> timing is RollingBack)); // checks startup_lease_phase_result with check_startup_lease_phase in fenced_timeout::driver::startup_rollback_admission_keeps_exact_timing_and_refusals
}

pub fn check_startup_confirm_rollback_cause(observed: StartupReadbackConfirmed<()>, cause: RollbackCause) {
    let outcome = startup_confirm_rollback_cause(observed, cause);
    let applied = startup_confirm_rollback_cause(StartupReadbackConfirmed::Applied(()), RollbackCause::Deadline);
    let replayed = startup_confirm_rollback_cause(StartupReadbackConfirmed::Replayed(()), RollbackCause::EffectRefused);
    let stale = startup_confirm_rollback_cause(StartupReadbackConfirmed::StaleFence, RollbackCause::Deadline);
    let replaced = startup_confirm_rollback_cause(StartupReadbackConfirmed::Superseded, RollbackCause::EffectRefused);
    let ghost exact_confirmation = applied == StartupReadbackConfirmed::Applied(RollbackCause::Deadline)
        && replayed == StartupReadbackConfirmed::Replayed(RollbackCause::EffectRefused)
        && stale is StaleFence && replaced is Superseded
        && (outcome is Replayed <==> observed is Replayed)
        && (outcome is Replayed ==> outcome == StartupReadbackConfirmed::Replayed(cause));
    assert(exact_confirmation); // checks startup_confirm_rollback_cause_result with check_startup_confirm_rollback_cause in fenced_timeout::driver::startup_rollback_cause_survives_confirmation_and_readback
}

pub fn check_startup_retry_within_deadline(ready_at_ms: i64, deadline_ms: i64) {
    let recorded = startup_retry_within_deadline(ready_at_ms, deadline_ms);
    let at_deadline = startup_retry_within_deadline(300, 300);
    let too_late = startup_retry_within_deadline(301, 300);
    assert(at_deadline && !too_late && (recorded <==> ready_at_ms <= deadline_ms)); // checks startup_retry_within_deadline_result with check_startup_retry_within_deadline in fenced_timeout::driver::startup_retry_accepts_deadline_equality_without_overflow
}

pub fn check_startup_retry_attempt(attempt: u32) {
    let plan = startup_retry_attempt(attempt);
    let first = startup_retry_attempt(0);
    let last = startup_retry_attempt(u32::MAX);
    let ghost positions = plan.current as int == attempt as int
        && plan.next as int == attempt as int + 1
        && plan.increment == 1;
    assert(positions && first.next == 1 && last.next == 4_294_967_296i64); // checks startup_retry_attempt_result with check_startup_retry_attempt in fenced_timeout::driver::startup_retry_increments_the_exact_attempt_without_wrapping
}

pub fn check_startup_retry_admission(hold: Option<i64>, ready_at_ms: i64) {
    let plan = startup_retry_admission(hold, ready_at_ms);
    let priority = startup_retry_admission(Some(11), 302);
    let ordinary_retry = startup_retry_admission(None, 302);
    let ghost exact_hold = hold matches Some(wake) ==> plan == StartupRetryAdmission::Hold(wake);
    let ghost ordinary = hold is None ==> plan == StartupRetryAdmission::Schedule(ready_at_ms);
    assert(exact_hold && ordinary && priority == StartupRetryAdmission::Hold(11) && ordinary_retry == StartupRetryAdmission::Schedule(302)); // checks startup_retry_admission_result with check_startup_retry_admission in fenced_timeout::driver::startup_hold_takes_priority_over_the_ordinary_retry_deadline
}

pub fn check_startup_deadline_guard(timing: StartupLeaseTiming) {
    let actual = startup_deadline_guard(timing);
    let executing = startup_deadline_guard(StartupLeaseTiming::Executing);
    let expired = startup_deadline_guard(StartupLeaseTiming::ExecutionExpired);
    let rollback = startup_deadline_guard(StartupLeaseTiming::RollingBack);
    let ghost general = (actual is None <==> timing is RollingBack)
        && (timing is ExecutionExpired ==> actual == Some(StartupDeadlineGuard::AtOrAfter { headroom_ms: 3_000 }))
        && (timing is Executing ==> actual == Some(StartupDeadlineGuard::BeforeDeadline));
    let ghost examples = executing == Some(StartupDeadlineGuard::BeforeDeadline)
        && expired == Some(StartupDeadlineGuard::AtOrAfter { headroom_ms: 3_000 })
        && rollback is None;
    assert(general && examples); // checks startup_deadline_guard_result with check_startup_deadline_guard in fenced_timeout::driver::startup_deadline_guard_preserves_the_three_timing_modes
}

pub fn check_startup_owner_write_confirmation<E>(observed: StartupOwnerWrite<E>) {
    let ghost original = observed;
    let actual = startup_owner_write_confirmation(observed);
    let ghost outcome = actual;
    let applied = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Written { authority_current: true });
    let displaced = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Written { authority_current: false });
    let conflict = startup_owner_write_confirmation::<u8>(StartupOwnerWrite::Conflict);
    let failed = startup_owner_write_confirmation(StartupOwnerWrite::Failed(41u8));
    let ghost exact = (outcome == Ok(StartupReadbackConfirmed::Applied(())) <==>
        original == (StartupOwnerWrite::Written { authority_current: true }))
        && (original matches StartupOwnerWrite::Failed(error) ==> outcome == Err(error))
        && (outcome == Ok(StartupReadbackConfirmed::Superseded) <==>
            (original is Conflict || original == (StartupOwnerWrite::Written { authority_current: false })));
    let ghost examples = applied == Ok(StartupReadbackConfirmed::Applied(()))
        && displaced == Ok(StartupReadbackConfirmed::Superseded)
        && conflict == Ok(StartupReadbackConfirmed::Superseded)
        && failed == Err(41u8);
    assert(exact && examples); // checks startup_owner_write_confirmation_result with check_startup_owner_write_confirmation in fenced_timeout::driver::startup_owner_write_requires_current_authority
}

pub fn check_startup_open_pin_fields<B, S>(
    payload: Option<B>, provenance: Option<B>, resolved_skills: Option<S>,
) {
    let ghost stored_payload = payload;
    let ghost stored_provenance = provenance;
    let ghost has_skills = resolved_skills is Some;
    let actual = startup_open_pin_fields(payload, provenance, resolved_skills);
    let ghost observed = actual;
    let initial = startup_open_pin_fields::<u8, u8>(None, None, None);
    let skills_only = startup_open_pin_fields::<u8, u8>(None, None, Some(7));
    let pinned = startup_open_pin_fields::<u8, u8>(Some(11), Some(29), Some(7));
    let ghost empty = stored_payload is None && stored_provenance is None && !has_skills;
    let ghost carries_both = match observed {
        StartupOpenPinFields::Pinned { payload, provenance } =>
            stored_payload == Some(payload) && stored_provenance == Some(provenance),
        _ => !(stored_payload is Some && stored_provenance is Some),
    };
    let ghost examples = initial == StartupOpenPinFields::Initial
        && skills_only == StartupOpenPinFields::Corrupt
        && pinned == (StartupOpenPinFields::Pinned { payload: 11, provenance: 29 });
    assert((observed is Initial <==> empty) && carries_both && examples); // checks startup_open_pin_fields_result with check_startup_open_pin_fields in fenced_timeout::driver::startup_open_pin_requires_both_stored_identity_fields
}

pub fn check_startup_write_completion<T, W, E>(
    attempt: StartupTransactionOutcome<(StartupReadbackConfirmed<T>, Option<W>), E>,
) {
    let ghost original = attempt;
    let actual = startup_write_completion(attempt);
    let ghost action = actual;
    let known = startup_write_completion(StartupTransactionOutcome::<_, u8>::Settled((StartupReadbackConfirmed::Replayed(()), Some(27u8))));
    let witnessed = startup_write_completion(StartupTransactionOutcome::Unknown((StartupReadbackConfirmed::Applied(()), Some(29u8)), 8u8));
    let unproven = startup_write_completion(StartupTransactionOutcome::<(StartupReadbackConfirmed<()>, Option<u8>), u8>::Unknown((StartupReadbackConfirmed::Applied(()), None), 9u8));
    let exhausted = startup_write_completion::<(), u8, u8>(StartupTransactionOutcome::Exhausted(11u8));
    let late = startup_write_completion::<(), u8, u8>(StartupTransactionOutcome::Deadline);
    let ghost original_witness = (action matches StartupWriteCompletion::Readback(witness) ==>
        original matches StartupTransactionOutcome::Unknown((_, Some(saved)), _) && witness == saved)
        && (action is Readback <==> original matches StartupTransactionOutcome::Unknown((_, Some(_)), _));
    let ghost examples = known == StartupWriteCompletion::Confirmed(StartupReadbackConfirmed::Replayed(()))
        && witnessed == StartupWriteCompletion::Readback(29u8)
        && unproven == StartupWriteCompletion::DriverError(9u8)
        && exhausted == StartupWriteCompletion::DriverError(11u8) && late is Deadline;
    assert(original_witness && examples); // checks startup_write_completion_result with check_startup_write_completion in fenced_timeout::driver::startup_open_pin_only_reads_back_an_unknown_write_with_a_witness
}

pub fn check_startup_write_witness<W>(observed: StartupReadbackConfirmed<()>, witness: W) {
    let ghost original = witness;
    let wrote = startup_write_witness(observed, witness);
    let ghost result = wrote;
    let applied = startup_write_witness(StartupReadbackConfirmed::Applied(()), 23u8);
    let replay = startup_write_witness(StartupReadbackConfirmed::Replayed(()), 23u8);
    let stale = startup_write_witness(StartupReadbackConfirmed::StaleFence, 23u8);
    let superseded = startup_write_witness(StartupReadbackConfirmed::Superseded, 23u8);
    let ghost exact = result.0.0 == observed && (result.1 <==> observed is Applied)
        && (result.0.1 == Some(original) <==> observed is Applied)
        && (result.0.1 is None <==> !(observed is Applied));
    assert(exact && applied == ((StartupReadbackConfirmed::Applied(()), Some(23u8)), true) && replay == ((StartupReadbackConfirmed::Replayed(()), None), false) && stale == ((StartupReadbackConfirmed::StaleFence, None), false) && superseded == ((StartupReadbackConfirmed::Superseded, None), false)); // checks startup_write_witness_result with check_startup_write_witness in fenced_timeout::driver::startup_open_transition_only_commits_an_applied_write
}

pub fn check_startup_store_context_matches(
    resource: &str, observed: &StartupLeaseObservation<'_>, receiver_epoch: u64,
    agent: &str, claim: &StartupLeaseObservation<'_>, claim_epoch: Option<u64>,
) {
    let actual = startup_store_context_matches(resource, observed, receiver_epoch, agent, claim, claim_epoch);
    let admitted = StartupLeaseObservation {
        id: "Open", kind: MajorOpKind::StartAgent, fence: 5, owner: "member",
        until_ms: 41, deadline_ms: 50, phase: StartupRollbackPhase::Executing, origin: 3,
    };
    let other_fence = StartupLeaseObservation { fence: 6, ..admitted };
    let matching = startup_store_context_matches("Agent", &admitted, 9, "Agent", &admitted, Some(9));
    let displaced = startup_store_context_matches("Agent", &other_fence, 9, "Agent", &admitted, Some(9));
    let absent = startup_store_context_matches("Agent", &admitted, 9, "Agent", &admitted, None);
    let ghost exact = actual <==> resource@ == agent@ && observed.id@ == claim.id@
        && observed.fence == claim.fence && claim_epoch == Some(receiver_epoch);
    assert(exact && matching && !displaced && !absent); // checks startup_store_context_result with check_startup_store_context_matches in fenced_timeout::driver::startup_store_context_requires_the_numbered_claim
}

pub fn check_startup_store_owner_matches(
    owner: StartupStoreOwnerIdentity<'_>, agent: &str, claim: &StartupLeaseObservation<'_>, claim_epoch: Option<u64>,
) {
    let actual = startup_store_owner_matches(owner, agent, claim, claim_epoch);
    let admitted = StartupLeaseObservation {
        id: "Open", kind: MajorOpKind::StartAgent, fence: 5, owner: "member",
        until_ms: 41, deadline_ms: 50, phase: StartupRollbackPhase::Executing, origin: 3,
    };
    let token = StartupStoreOwnerIdentity { agent_id: "Agent", instance_id: "member", epoch: 9, protocol: 4 };
    let different_member = StartupStoreOwnerIdentity { instance_id: "other", ..token };
    let matching = startup_store_owner_matches(token, "Agent", &admitted, Some(9));
    let foreign = startup_store_owner_matches(different_member, "Agent", &admitted, Some(9));
    let absent = startup_store_owner_matches(token, "Agent", &admitted, None);
    proof {
        reveal_strlit("member");
        reveal_strlit("other");
    }
    let ghost exact = actual <==> owner.agent_id@ == agent@ && owner.instance_id@ == claim.owner@
        && claim_epoch == Some(owner.epoch);
    assert(exact && matching && !foreign && !absent); // checks startup_store_owner_result with check_startup_store_owner_matches in fenced_timeout::driver::startup_store_owner_requires_the_claimed_member
}

pub fn check_startup_open_origin(lease: &StartupLeaseObservation<'_>) {
    let observed = startup_open_origin(lease);
    let ghost result = observed;
    let first = StartupLeaseObservation {
        id: "open", kind: MajorOpKind::StartAgent, fence: 17, owner: "worker",
        until_ms: 100, deadline_ms: 1000, phase: StartupRollbackPhase::Executing, origin: 17,
    };
    let admitted = startup_open_origin(&first);
    let takeover = startup_open_origin(&StartupLeaseObservation { fence: 18, ..first });
    let future_origin = startup_open_origin(&StartupLeaseObservation { origin: 19, ..first });
    let rollback = startup_open_origin(&StartupLeaseObservation {
        phase: StartupRollbackPhase::FencingRollback, origin: 0, ..first
    });
    let ghost exact = (result is NotExecuting <==> lease.phase is FencingRollback)
        && (result is Corrupt <==> lease.phase is Executing && (lease.origin == 0 || lease.fence < lease.origin))
        && ((result matches StartupOpenOrigin::Use(origin) && origin == lease.origin)
            <==> lease.phase is Executing && 0 < lease.origin <= lease.fence)
        && admitted == StartupOpenOrigin::Use(17) && takeover == StartupOpenOrigin::Use(17)
        && future_origin == StartupOpenOrigin::Corrupt && rollback == StartupOpenOrigin::NotExecuting;
    assert(exact); // checks startup_open_origin_result with check_startup_open_origin in fenced_timeout::driver::startup_open_origin_preserves_the_original_fence
}

pub fn check_startup_snapshot_action<E>(observation: Result<StartupReadbackConfirmed<()>, E>) {
    let ghost original = observation;
    let selected = startup_snapshot_action(observation);
    let ghost action = selected;
    let committed = startup_snapshot_action::<u8>(Ok(StartupReadbackConfirmed::Replayed(())));
    let applied = startup_snapshot_action::<u8>(Ok(StartupReadbackConfirmed::Applied(())));
    let unavailable = startup_snapshot_action(Err(13u8));
    let ghost expected = (action is ConfirmReplay <==> original matches Ok(StartupReadbackConfirmed::Replayed(_)))
        && (action matches StartupSnapshotAction::Abort(retained) ==> retained == original)
        && committed is ConfirmReplay
        && applied == StartupSnapshotAction::Abort(Ok(StartupReadbackConfirmed::Applied(())))
        && unavailable == StartupSnapshotAction::Abort(Err(13u8));
    assert(expected); // checks startup_snapshot_action_result with check_startup_snapshot_action in fenced_timeout::driver::startup_snapshot_only_commits_the_replay_witness
}

pub fn check_startup_readback_confirmation<T, E>(
    commit: StartupCommitResolution<E>, current: bool, receipt: T,
) {
    let ghost original = commit;
    let ghost original_receipt = receipt;
    let confirmation = startup_readback_confirmation(commit, current, receipt);
    let ghost result = confirmation;
    let replayed = startup_readback_confirmation(StartupCommitResolution::<u8>::Committed, true, 73u64);
    let displaced = startup_readback_confirmation(StartupCommitResolution::<u8>::Committed, false, 73u64);
    let retry = startup_readback_confirmation(StartupCommitResolution::Retry(3u8), true, 73u64);
    let unknown = startup_readback_confirmation(StartupCommitResolution::Unknown(4u8), true, 73u64);
    let failed = startup_readback_confirmation(StartupCommitResolution::Failed(5u8), true, 73u64);
    let ghost orphaned = result matches Some(StartupReadbackConfirmed::Superseded);
    let ghost same_receipt = result matches Some(StartupReadbackConfirmed::Replayed(saved)) && saved == original_receipt;
    let ghost expected = (orphaned <==> original is Committed && !current)
        && (same_receipt <==> original is Committed && current)
        && (result is None <==> !(original is Committed))
        && displaced == Some(StartupReadbackConfirmed::Superseded)
        && replayed == Some(StartupReadbackConfirmed::Replayed(73u64))
        && retry is None && unknown is None && failed is None;
    assert(expected); // checks startup_readback_confirmation_result with check_startup_readback_confirmation in fenced_timeout::driver::startup_readback_requires_commit_and_current_scope
}

pub fn check_startup_agent_slot(target: &StartupSlotTarget) {
    let result = startup_agent_slot(target);
    let ghost same_identity = target matches StartupSlotTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence }
        ==> result matches Some(pinned) && pinned.runtime_id@ == runtime_id@
            && pinned.boot_id@ == boot_id@ && pinned.slot@ == slot@
            && pinned.authority_fence == *authority_fence;
    let concrete = StartupSlotTarget::AgentSlot {
        runtime_id: String::new(), boot_id: String::new(), slot: String::new(), authority_fence: 97,
    };
    let selected = startup_agent_slot(&concrete);
    let allocation = StartupSlotTarget::Allocation {
        allocation_id: String::new(), claim: None, controller: None,
    };
    let refused = startup_agent_slot(&allocation);
    assert(same_identity && (selected matches Some(fields) && fields.authority_fence == 97) && refused is None); // checks startup_agent_slot_result with check_startup_agent_slot in fenced_timeout::driver::startup_purge_preserves_target_and_refusal_order
    assert(result is None <==> !(target is AgentSlot));
}

pub fn check_startup_purge_reservation<P>(reserved: Option<P>, current: bool) {
    let result = startup_purge_reservation(reserved, current);
    let ghost routing = (result is Superseded <==> !current)
        && (result is Wait <==> current && reserved is None)
        && (result is Use <==> current && reserved is Some);
    assert(routing); // checks startup_purge_reservation_result with check_startup_purge_reservation in fenced_timeout::driver::startup_purge_preserves_target_and_refusal_order
    assert(result matches StartupPurgeReservation::Use(plan) ==> reserved == Some(plan));
}

pub fn check_startup_purge_custody<C>(custody: &Option<C>, scope: Option<bool>) {
    let result = startup_purge_custody(custody, scope);
    let ghost routing = (result is StaleFence <==> custody is None)
        && (result is ReadScope <==> custody is Some && scope is None)
        && (result is Superseded <==> custody is Some && scope == Some(false))
        && (result is Send <==> custody is Some && scope == Some(true));
    assert(routing); // checks startup_purge_custody_result with check_startup_purge_custody in fenced_timeout::driver::startup_purge_preserves_target_and_refusal_order
}

pub fn check_startup_worktree_rollback_scope(kind: MajorOpKind, phase: StartupRollbackPhase) {
    let admitted = startup_worktree_rollback_scope(kind, phase);
    let fenced_start = startup_worktree_rollback_scope(MajorOpKind::StartAgent, StartupRollbackPhase::FencingRollback);
    let executing_start = startup_worktree_rollback_scope(MajorOpKind::StartAgent, StartupRollbackPhase::Executing);
    let fenced_stop = startup_worktree_rollback_scope(MajorOpKind::StopAgent, StartupRollbackPhase::FencingRollback);
    assert((admitted <==> (kind is StartAgent && phase is FencingRollback)) && fenced_start && !executing_start && !fenced_stop); // checks startup_worktree_rollback_scope_result with check_startup_worktree_rollback_scope in fenced_timeout::driver::startup_worktree_rollback_requires_exact_scope_and_evidence
}

pub fn check_startup_worktree_rollback_evidence(
    open_key: &str, effect_key: &str, pin: &str, detail: &str,
) {
    let accepted = startup_worktree_rollback_evidence(open_key, effect_key, pin, detail);
    let ghost bytes = pin.spec_bytes();
    let ghost pin_matches = bytes.len() == 64 && (forall|i: int| 0 <= i < bytes.len()
        ==> (48 <= #[trigger] bytes[i] <= 57 || 65 <= bytes[i] <= 70 || 97 <= bytes[i] <= 102));
    assert(accepted <==> (open_key@ == effect_key@ && pin_matches && detail@.len() > 0)); // checks startup_worktree_rollback_evidence_result with check_startup_worktree_rollback_evidence in fenced_timeout::driver::startup_worktree_rollback_requires_exact_scope_and_evidence
}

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

pub fn check_startup_open_material<M>(material: M) {
    let read = require_startup_open_material::<M, u64>(Ok(Some(material)));
    assert(read == Ok(material));
    let present = require_startup_open_material::<u64, u64>(Ok(Some(87)));
    assert(present == Ok(87));
    let absent = require_startup_open_material::<u64, u64>(Ok(None));
    assert(absent == Err(StartupOpenMaterialRefusal::StaleFence));
    let unavailable = require_startup_open_material::<u64, u64>(Err(19));
    assert(unavailable == Err(StartupOpenMaterialRefusal::Store(19))); // checks startup_open_material_result with check_startup_open_material in fenced_timeout::driver::startup_open_material_keeps_unavailable_distinct_from_stale_custody
}

pub fn check_startup_open_pin<E>(written: Result<Confirmed<()>, E>) {
    let applied = require_startup_open_pin::<u64>(Ok(Confirmed::Applied(())));
    let replayed = require_startup_open_pin::<u64>(Ok(Confirmed::Replayed(())));
    let stale = require_startup_open_pin::<u64>(Ok(Confirmed::StaleFence));
    let displaced = require_startup_open_pin::<u64>(Ok(Confirmed::Superseded));
    let unavailable = require_startup_open_pin(Err(37u64));
    let ghost original = written;
    let actual = require_startup_open_pin(written);
    let ghost route = actual;
    let ghost durable = route is Ok <==> ((original matches Ok(Confirmed::Applied(_))) || (original matches Ok(Confirmed::Replayed(_))));
    let ghost fenced = original matches Ok(Confirmed::StaleFence) ==> route matches Err(StartupOpenPinRefusal::StaleFence);
    let ghost superseded = original matches Ok(Confirmed::Superseded) ==> route matches Err(StartupOpenPinRefusal::Superseded);
    let ghost original_error = original matches Err(error) ==> route matches Err(StartupOpenPinRefusal::Store(retained)) && retained == error;
    assert(applied is Ok && replayed is Ok);
    assert(displaced matches Err(StartupOpenPinRefusal::Superseded) && unavailable matches Err(StartupOpenPinRefusal::Store(37u64)));
    assert((stale matches Err(StartupOpenPinRefusal::StaleFence)) && durable && fenced && superseded && original_error); // checks startup_open_pin_result with check_startup_open_pin in fenced_timeout::driver::startup_open_requires_a_confirmed_pin_and_keeps_refusals
}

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
