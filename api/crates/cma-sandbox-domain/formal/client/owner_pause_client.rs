use cma_sandbox_domain::owner_pause::interrupt_authority::{credit_interrupt_identity_rule, credit_interrupt_candidate_rule};
use cma_sandbox_domain::owner_pause::credit_dispatch_route_rule;
use cma_sandbox_domain::owner_pause::credit_comparison_one_answer;
use cma_sandbox_domain::owner_pause::interrupt_authority::credit_interrupt_dispatch_one_answer;
use cma_sandbox_domain::owner_pause::credit_dispatch_route_one_answer;
use cma_sandbox_domain::owner_pause::interrupt_authority::{
    credit_interrupt_lookup_error, CreditInterruptLookupError, CreditInterruptLookupFailure,
};
use cma_sandbox_domain::owner_pause::pause_admission::{
    credit_pause_action_allowed, credit_pause_fresh_route, credit_pause_incarnation_matches, credit_pause_owner_epoch,
    credit_pause_retained_replay, CreditPauseFreshRoute,
};
use cma_sandbox_domain::owner_pause::stop_commit::{
    credit_interrupt_admission_effect, credit_interrupt_body_error, credit_pause_transaction, credit_stop_commit_effect,
    CreditInterruptAdmissionEffect, CreditInterruptBodyError, CreditInterruptBodyFailure, CreditStopCommit, CreditStopCommitEffect,
    CreditPauseFailure, CreditPauseStage, CreditPauseTransaction, CreditStopWrite,
};
use cma_sandbox_domain::owner_pause::interrupt_authority::{
    credit_interrupt_candidate_matches, credit_interrupt_identity_matches, credit_interrupt_live_custody,
    credit_interrupt_live_source_matches, credit_interrupt_marker, CreditInterruptFacts,
    CreditInterruptIdentity, CreditInterruptMarker,
};
use cma_sandbox_domain::owner_pause::interrupt_reservation::{
    credit_interrupt_apply_effect, credit_interrupt_personal_policy, credit_interrupt_reservation_step,
    credit_interrupt_saved_target_matches, credit_interrupt_source_count, credit_interrupt_source_matches,
    CreditInterruptApplyEffect, CreditInterruptApplyResult, CreditInterruptAttempt,
    CreditInterruptReservationStep, CreditInterruptSourceCount,
};
use cma_sandbox_domain::owner_pause::episode_receipts::{
    credit_episode_evidence, credit_episode_expectations_complete,
    credit_episode_expectations_distinct, credit_episode_receipt_route,
    CreditEpisodeEvidence, CreditEpisodeReceipt, CreditEpisodeReceiptRoute,
};
use cma_sandbox_domain::owner_pause::{
    credit_active_turns, credit_interrupt_action_target_matches, credit_interrupt_retryable, credit_interrupt_target_matches, credit_pause_agent_ready,
    credit_drain_step, credit_pause_cause, credit_pause_episode_matches, credit_pause_target_matches, revive_may_write,
    CreditDrainState, CreditDrainStep, CreditInterruptCoordinates, CreditInterruptProgress, CreditInterruptRejection, CreditInterruptSnapshot, CreditPauseCoordinates,
    CreditPauseSnapshot, CreditInterruptStatus, CreditStopAction, CreditStopTarget, OwnerPauseCause,
};
use cma_sandbox_domain::owner_pause::source_terminal::{
    credit_source_custody_matches, credit_source_dispatch_matches, credit_source_terminal_result,
    CreditSourceCustody, CreditSourceEvidenceError,
};

use cma_sandbox_domain::{lease::MajorOpKind, status::{AgentStatus, SandboxStatus}, OpExecPhase};
use cma_sandbox_domain::owner_pause::{
    credit_cohort_has_birth, credit_dispatch_route, credit_dispatch_write_accepted, credit_pause_cohort,
    CreditDispatchRoute, CreditPauseAgentBirth, CreditPauseCohort, CreditPauseCohortMember,
};
use vstd::prelude::*;

verus! {

fn check_credit_interrupt_saved_target(saved: &CreditStopTarget, requested: &CreditStopTarget, payer: &str, owner: &str) {
    let matched = credit_interrupt_saved_target_matches(saved, requested, payer, owner);
    let ghost action_differs = match (&saved.action, &requested.action) {
        (CreditStopAction::Pause, CreditStopAction::Pause) => false,
        (
            CreditStopAction::Interrupt { agent: left, agent_created_at: left_birth, agent_runtime_generation: left_gen, turn: left_turn },
            CreditStopAction::Interrupt { agent: right, agent_created_at: right_birth, agent_runtime_generation: right_gen, turn: right_turn },
        ) => left.0@ != right.0@ || left_birth@ != right_birth@ || left_gen != right_gen || left_turn != right_turn,
        _ => true,
    };
    let ghost different = action_differs || saved.sandbox.0@ != requested.sandbox.0@
        || saved.sandbox_created_at@ != requested.sandbox_created_at@
        || saved.runtime_generation != requested.runtime_generation || payer@ != owner@;
    assert(matched == !different); // checks credit_interrupt_saved_target_rule with owner_pause_client::check_credit_interrupt_saved_target in owner_pause::credit_interrupt_replay_requires_exact_target_and_payer
}

fn check_credit_interrupt_personal_policy(personal: Option<Result<bool, u64>>) {
    let allowed = credit_interrupt_personal_policy(personal);
    let ghost refused = personal matches Some(Err(_)) || personal == Some(Ok(false));
    assert(allowed == !refused); // checks credit_interrupt_personal_policy_rule with owner_pause_client::check_credit_interrupt_personal_policy in owner_pause::credit_interrupt_replay_requires_exact_target_and_payer
}

fn check_credit_interrupt_apply(result: CreditInterruptApplyResult) {
    let effect = credit_interrupt_apply_effect(result);
    let ghost expected = match result {
        CreditInterruptApplyResult::Existing => CreditInterruptApplyEffect::StagedPending,
        CreditInterruptApplyResult::NotAdmitted => CreditInterruptApplyEffect::StandingUnconfirmed,
        _ => CreditInterruptApplyEffect::Corrupt,
    };
    assert(effect == expected); // checks credit_interrupt_apply_rule with owner_pause_client::check_credit_interrupt_apply in owner_pause::credit_interrupt_apply_stages_only_a_reserved_command
}

fn check_credit_source_terminal_result(evidence: Result<Result<bool, u64>, CreditSourceEvidenceError<u64, u64>>) {
    let result = credit_source_terminal_result(evidence);
    let ghost expected = match evidence {
        Ok(Ok(true)) => Ok(true),
        Ok(Err(error)) | Err(CreditSourceEvidenceError::Apply(error)) => Err(error),
        _ => Ok(false),
    };
    assert(result == expected); // checks credit_source_terminal_result_rule with owner_pause_client::check_credit_source_terminal_result in owner_pause::credit_source_keeps_the_actual_terminal_evidence
}

fn check_credit_interrupt_lookup_error(failure: CreditInterruptLookupFailure) {
    let error = credit_interrupt_lookup_error(failure);
    let ghost exact =
        (error is Conflict) == (failure is StaleClaim || failure is Conflict)
        && (error is NotFound) == (failure is NotFound)
        && (error is Corrupt) == (failure is Corrupt)
        && (error is Unavailable) == (failure is Other);
    assert(exact); // checks credit_interrupt_lookup_error_rule with owner_pause_client::check_credit_interrupt_lookup_error in owner_pause::credit_interrupt_access_error_keeps_classification
}

fn check_credit_pause_incarnation(target: CreditPauseCoordinates<'_>, observed: CreditPauseSnapshot<'_>) {
    let accepted = credit_pause_incarnation_matches(target, observed);
    let ghost changed = target.payer@ != observed.payer@ || target.sandbox@ != observed.sandbox@
        || target.created_at@ != observed.created_at@ || observed.retired_at.is_some()
        || target.generation != observed.generation_high_water;
    assert(accepted == !changed); // checks credit_pause_incarnation_rule with owner_pause_client::check_credit_pause_incarnation in owner_pause::credit_pause_replay_requires_same_incarnation
}

fn check_credit_pause_action(action: &CreditStopAction) {
    let allowed = credit_pause_action_allowed(action);
    assert(allowed == !(action is Interrupt)); // checks credit_pause_action_rule with owner_pause_client::check_credit_pause_action in owner_pause::credit_pause_opens_only_for_pause
}

fn check_credit_pause_retained_replay(status: SandboxStatus, cause: Option<&str>, operation: Option<(MajorOpKind, &str)>, expected: &str) {
    let replay = credit_pause_retained_replay(status, cause, operation, expected);
    let ghost exact_operation = match operation {
        Some((MajorOpKind::PauseSandbox, id)) => id@ == expected@,
        _ => false,
    };
    let ghost exact_cause = match cause { Some(label) => label@ == "credit_stop"@, _ => false };
    assert(replay == (exact_cause && exact_operation && matches!(status, SandboxStatus::Pausing | SandboxStatus::Paused))); // checks credit_pause_retained_replay_rule with owner_pause_client::check_credit_pause_retained_replay in owner_pause::credit_pause_replay_requires_same_incarnation
}

fn check_credit_pause_fresh_route(personal: Option<bool>, eligible: bool) {
    let route = credit_pause_fresh_route(personal, eligible);
    let ghost expected = match (personal, eligible) {
        (Some(false), _) => CreditPauseFreshRoute::TargetChanged,
        (_, false) => CreditPauseFreshRoute::PendingDrain,
        (_, true) => CreditPauseFreshRoute::Stage,
    };
    assert(route == expected); // checks credit_pause_fresh_route_rule with owner_pause_client::check_credit_pause_fresh_route in owner_pause::credit_pause_fresh_work_qualifies_owner_and_epoch
}

fn check_credit_pause_owner_epoch(stored: u64, old_lease: bool) {
    let epoch = credit_pause_owner_epoch(stored, old_lease);
    let ghost expected = if stored > 0 { Some(stored) } else if old_lease { None } else { Some(1u64) };
    assert(epoch == expected); // checks credit_pause_owner_epoch_rule with owner_pause_client::check_credit_pause_owner_epoch in owner_pause::credit_pause_fresh_work_qualifies_owner_and_epoch
}

fn check_credit_stop_commit(write: CreditStopWrite, commit: CreditStopCommit<u64>) {
    let effect = credit_stop_commit_effect(write, commit);
    let ghost exact = match commit {
        CreditStopCommit::Committed => effect is Notify,
        CreditStopCommit::Retry => effect is Pending,
        CreditStopCommit::Unknown(original) => if write is Pause {
            effect matches CreditStopCommitEffect::ConfirmPause(error) && error == original
        } else {
            effect is Pending
        },
        CreditStopCommit::Failed(original) => effect matches CreditStopCommitEffect::Unavailable(error) && error == original,
    };
    assert(exact); // checks credit_stop_commit_rule with owner_pause_client::check_credit_stop_commit in owner_pause::credit_stop_commit_requires_exact_confirmation
}

fn check_credit_pause_transaction(staged: Result<CreditPauseStage<u64, u64>, CreditPauseFailure<u64>>) {
    let effect = credit_pause_transaction(staged);
    let ghost exact = match staged {
        Ok(CreditPauseStage::Staged(expected)) => effect matches CreditPauseTransaction::Commit(receipt) && receipt == expected,
        Ok(CreditPauseStage::NoWrite(expected)) => effect matches CreditPauseTransaction::AbortWithProgress(progress) && progress == expected,
        Err(CreditPauseFailure::Domain(expected) | CreditPauseFailure::Driver { error: expected, confirmed_retry: false }) =>
            effect matches CreditPauseTransaction::AbortAndPropagate(error) && error == expected,
        _ => effect is AbortAndWait,
    };
    assert(exact); // checks credit_pause_transaction_rule with owner_pause_client::check_credit_pause_transaction in owner_pause::credit_pause_aborts_without_a_staged_receipt
}

fn check_credit_interrupt_admission(staged: bool, pending: bool) {
    let effect = credit_interrupt_admission_effect(staged, pending);
    let ghost expected = if !pending || !staged {
        CreditInterruptAdmissionEffect::Retain
    } else {
        CreditInterruptAdmissionEffect::Commit
    };
    assert(effect == expected); // checks credit_interrupt_admission_rule with owner_pause_client::check_credit_interrupt_admission in owner_pause::credit_interrupt_commit_requires_new_admission
}

fn check_credit_interrupt_body_error(failure: CreditInterruptBodyFailure) {
    let result = credit_interrupt_body_error(failure);
    let ghost expected = match failure {
        CreditInterruptBodyFailure::Conflict | CreditInterruptBodyFailure::QueueFull
        | CreditInterruptBodyFailure::ControlBusy | CreditInterruptBodyFailure::Driver { confirmed_retry: true } => CreditInterruptBodyError::Busy,
        CreditInterruptBodyFailure::Driver { confirmed_retry: false } | CreditInterruptBodyFailure::OtherDomain => CreditInterruptBodyError::Unavailable,
        _ => CreditInterruptBodyError::Changed,
    };
    assert(result == expected); // checks credit_interrupt_body_error_rule with owner_pause_client::check_credit_interrupt_body_error in owner_pause::credit_interrupt_commit_requires_new_admission
}

fn check_credit_interrupt_marker(marker: Result<Option<u64>, ()>, dispatch: bool) {
    let result = credit_interrupt_marker(marker, dispatch);
    let ghost exact = match marker {
        Ok(Some(value)) => result matches CreditInterruptMarker::Credit(original) && original == value,
        Ok(None) if !dispatch => result is Ordinary,
        _ => result is Corrupt,
    };
    assert(exact); // checks credit_interrupt_marker_rule with owner_pause_client::check_credit_interrupt_marker in owner_pause::credit_interrupt_marker_never_falls_back_on_corruption
}

fn check_credit_interrupt_identity(
    expected: CreditInterruptIdentity<'_>, actual: CreditInterruptIdentity<'_>,
    facts: CreditInterruptFacts<'_>, saved: Option<&u64>, work: Option<&u64>,
) {
    let accepted = credit_interrupt_identity_matches(expected, actual, facts, saved, work,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (left == right) { *left == *right });
    let ghost exact = actual.source_reference@ == expected.source_reference@
        && actual.command@ == expected.command@ && actual.authority@ == expected.authority@
        && actual.correlation@ == expected.correlation@ && actual.key_digest@ == expected.key_digest@
        && (if expected.policy > 0 { actual.policy == expected.policy } else { actual.policy == 1 });
    let ghost personal = match facts.owner {
        cma_types::resource_access::ResourceOwner::Person { subject } => subject.0@ == facts.payer.0@,
        _ => false,
    };
    let ghost internal = match facts.actor {
        cma_types::resource_access::ResourceActor::Api { subject, delegation_id } =>
            subject.0@ == facts.internal_subject@ && delegation_id.is_none(),
        _ => false,
    };
    let ghost permitted = !(facts.has_grant || facts.has_replay_principal)
        && saved == work && facts.api_source && internal
        && personal && facts.interrupt && facts.valid_episode;
    assert(accepted == (exact && permitted)); // checks credit_interrupt_identity_rule with owner_pause_client::check_credit_interrupt_identity in owner_pause::credit_interrupt_authority_binds_every_retained_field
}

fn check_credit_interrupt_candidate(original: &u64, presented: &u64, deadline: &str, presented_deadline: &str, terminal: bool) {
    let accepted = credit_interrupt_candidate_matches(original, presented, deadline, presented_deadline, terminal,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (left == right) { *left == *right });
    assert(accepted == !(terminal || original != presented || deadline@ != presented_deadline@)); // checks credit_interrupt_candidate_rule with owner_pause_client::check_credit_interrupt_candidate in owner_pause::credit_interrupt_live_authority_requires_unmodified_target
}

fn check_credit_interrupt_live_custody(sandbox: bool, agent: bool, policy: u64, expected: u64, personal: Option<bool>) {
    let accepted = credit_interrupt_live_custody(sandbox, agent, policy, expected, personal);
    let ghost policy_allows = match personal { Some(value) => value, None => true };
    assert(accepted == (sandbox && agent && policy == expected && policy_allows)); // checks credit_interrupt_live_custody_rule with owner_pause_client::check_credit_interrupt_live_custody in owner_pause::credit_interrupt_live_authority_requires_unmodified_target
}

fn check_credit_interrupt_live_source(terminal: bool, generation: Option<u64>, expected: u64) {
    let accepted = credit_interrupt_live_source_matches(terminal, generation, expected);
    assert(accepted == !(terminal || generation != Some(expected))); // checks credit_interrupt_live_source_rule with owner_pause_client::check_credit_interrupt_live_source in owner_pause::credit_interrupt_live_authority_requires_unmodified_target
}

fn check_credit_interrupt_attempt(current: Option<CreditInterruptAttempt<u64, u64>>) {
    let step = credit_interrupt_reservation_step(current);
    let ghost exact = match current {
        None => step matches CreditInterruptReservationStep::Reserve { attempt: 0, source: None },
        Some(previous) if previous.completed =>
            step matches CreditInterruptReservationStep::Replay(receipt) && receipt == previous.receipt,
        Some(previous) if !previous.undispatched_refusal => step is Pending,
        Some(previous) => {
            if previous.attempt >= 9_223_372_036_854_775_807u64 {
                step is AttemptExhausted
            } else {
                step matches CreditInterruptReservationStep::Reserve { attempt: next, source: Some(bound) }
                    && next > previous.attempt && next - previous.attempt == 1 && bound == previous.source
            }
        }
    };
    assert(exact); // checks credit_interrupt_attempt_rule with owner_pause_client::check_credit_interrupt_attempt in owner_pause::credit_interrupt_advances_only_a_qualified_attempt
}

fn check_credit_interrupt_source_count(count: usize) {
    let result = credit_interrupt_source_count(count);
    let ghost expected = if count == 0 { CreditInterruptSourceCount::Missing }
        else if count == 1 { CreditInterruptSourceCount::Single }
        else { CreditInterruptSourceCount::Conflicting };
    assert(result == expected); // checks credit_interrupt_source_count_rule with owner_pause_client::check_credit_interrupt_source_count in owner_pause::credit_interrupt_requires_one_exact_source
}

fn check_credit_interrupt_source(saved: Option<(&str, &str)>, command: &str, response: &str) {
    let result = credit_interrupt_source_matches(saved, command, response);
    let ghost changed = saved matches Some((id, key)) && (id@ != command@ || key@ != response@);
    assert(result == !changed); // checks credit_interrupt_source_rule with owner_pause_client::check_credit_interrupt_source in owner_pause::credit_interrupt_requires_one_exact_source
}

fn check_credit_episode_receipt(
    payer: &str, stored: &str, refused: bool, expected: Option<CreditEpisodeReceipt<'_>>,
    actual: CreditEpisodeReceipt<'_>,
) {
    let result = credit_episode_receipt_route(payer, stored, refused, expected, actual);
    let ghost route = if payer@ != stored@ {
        CreditEpisodeReceiptRoute::WrongPayer
    } else if refused {
        CreditEpisodeReceiptRoute::UndispatchedRefusal
    } else {
        match expected {
            None => CreditEpisodeReceiptRoute::UnlistedControl,
            Some(value) if value.agent@ == actual.agent@ && value.born_at@ == actual.born_at@
                && value.turn == actual.turn && value.generation == actual.generation =>
                CreditEpisodeReceiptRoute::ConsumeReceipt,
            Some(_) => CreditEpisodeReceiptRoute::ReceiptChanged,
        }
    };
    assert(result == route); // checks credit_episode_receipt_rule with owner_pause_client::check_credit_episode_receipt in owner_pause::credit_episode_retains_exact_receipt_custody
}

fn check_credit_episode_evidence(cutoff: Option<u64>, terminal: bool) {
    let result = credit_episode_evidence(cutoff, terminal);
    let ghost exact = match cutoff {
        Some(original) => result matches CreditEpisodeEvidence::Cutoff(saved) && saved == original,
        None => if terminal { result is TerminalSource } else { result is Pending },
    };
    assert(exact); // checks credit_episode_evidence_rule with owner_pause_client::check_credit_episode_evidence in owner_pause::credit_episode_requires_cutoff_or_terminal_source
}

fn check_credit_episode_distinct(submitted: usize, indexed: usize) {
    let distinct = credit_episode_expectations_distinct(submitted, indexed);
    assert(distinct == (submitted == indexed)); // checks credit_episode_distinct_rule with owner_pause_client::check_credit_episode_distinct in owner_pause::credit_episode_distinct_and_complete
}

fn check_credit_episode_complete(remaining: usize) {
    let complete = credit_episode_expectations_complete(remaining);
    assert(complete == (remaining == 0)); // checks credit_episode_complete_rule with owner_pause_client::check_credit_episode_complete in owner_pause::credit_episode_distinct_and_complete
}

fn check_credit_source_dispatch(terminal: bool, generation: Option<u64>, expected: u64) {
    let accepted = credit_source_dispatch_matches(terminal, generation, expected);
    assert(accepted == (terminal && generation == Some(expected))); // checks credit_source_dispatch_rule with owner_pause_client::check_credit_source_dispatch in owner_pause::credit_source_requires_terminal_dispatch_generation
}

fn check_credit_source_custody(
    expected: CreditSourceCustody<'_>, observed: CreditSourceCustody<'_>, turn: u64, active: Option<u64>,
) {
    let accepted = credit_source_custody_matches(expected, observed, turn, active);
    let ghost same_custody = expected.payer@ == observed.payer@
        && expected.sandbox@ == observed.sandbox@ && expected.agent_created_at@ == observed.agent_created_at@;
    assert(accepted == (same_custody && active != Some(turn))); // checks credit_source_custody_rule with owner_pause_client::check_credit_source_custody in owner_pause::credit_source_requires_original_agent_birth_and_closed_turn
}

fn check_credit_pause_agent_ready(status: AgentStatus, turn: Option<u64>, timeout: bool, work: bool, stop: bool, unresolved: bool, first_message: bool) {
    let actual = credit_pause_agent_ready(status, turn, timeout, work, stop, unresolved, first_message);
    let idle = credit_pause_agent_ready(AgentStatus::Ready, None, false, true, false, false, false);
    let live = credit_pause_agent_ready(AgentStatus::Ready, Some(4), false, true, false, false, false);
    let starting = credit_pause_agent_ready(AgentStatus::Starting, None, false, true, false, false, false);
    assert(actual == (matches!(status, AgentStatus::Ready | AgentStatus::Paused) && turn.is_none() && !timeout && work && !stop && !unresolved && !first_message) && idle && !live && !starting); // checks credit_pause_agent_ready_rule with owner_pause_client::check_credit_pause_agent_ready in owner_pause::credit_pause_agent_requires_a_settled_turn_and_writer
}

fn check_credit_pause_cause() {
    let missing = credit_pause_cause("person", "service", 1, None);
    let zero = credit_pause_cause("person", "service", 1, Some(0));
    let later = credit_pause_cause("person", "service", 1, Some(2));
    let exact = credit_pause_cause("person", "service", 1, Some(1));
    let same_episode = credit_pause_cause("person", "service", 9, Some(1));
    assert(missing.is_none() && zero.is_none() && later.is_none() && exact.is_some() && same_episode.is_some());
    let OwnerPauseCause::CreditStop(first) = exact.unwrap();
    let OwnerPauseCause::CreditStop(later) = same_episode.unwrap();
    let first = first.key();
    let later = later.key();
    assert(first.2 == 1 && later.2 == 1); // checks credit_pause_cause_rule with owner_pause_client::check_credit_pause_cause in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_key() {
    let cause = credit_pause_cause("a", "b", 9, Some(5));
    let OwnerPauseCause::CreditStop(episode) = cause.unwrap();
    let key = episode.key();
    assert(key.0@ == "a"@ && key.1@ == "b"@ && key.2 == 5); // checks credit_pause_key_rule with owner_pause_client::check_credit_pause_key in owner_pause::credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_episode_matches() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("s"); reveal_strlit("t"); }
    let original = credit_pause_cause("a", "s", 6, Some(6)).unwrap();
    let same = credit_pause_cause("a", "s", 8, Some(6)).unwrap();
    let newer = credit_pause_cause("a", "s", 8, Some(8)).unwrap();
    let other_person = credit_pause_cause("b", "s", 6, Some(6)).unwrap();
    let other_service = credit_pause_cause("a", "t", 6, Some(6)).unwrap();
    let same = credit_pause_episode_matches(original, same);
    let newer = credit_pause_episode_matches(original, newer);
    let other_person = credit_pause_episode_matches(original, other_person);
    let other_service = credit_pause_episode_matches(original, other_service);
    assert(same && !newer && !other_person && !other_service); // checks credit_pause_episode_matches_rule with owner_pause_client::check_credit_pause_episode_matches in owner_pause::credit_pause_drain_keeps_one_restriction_episode
}

fn check_credit_active_turns() {
    proof { reveal_with_fuel(cma_sandbox_domain::owner_pause::credit_active_turns_prefix, 6); }
    let roster = [(Some(9u64), Some(31u64)), (None, None), (Some(23u64), Some(18u64)), (Some(9u64), Some(45u64))];
    let late_missing = [(Some(9u64), Some(31u64)), (Some(23u64), None)];
    let early_missing = [(Some(23u64), None), (Some(9u64), Some(31u64))];
    let selected = credit_active_turns(&roster);
    let late = credit_active_turns(&late_missing);
    let early = credit_active_turns(&early_missing);
    assert((selected matches Some(interrupts) && interrupts@ =~= seq![(0usize, 9u64, 31u64), (2usize, 23u64, 18u64), (3usize, 9u64, 45u64)]) && late.is_none() && early.is_none()); // checks credit_active_turns_rule with owner_pause_client::check_credit_active_turns in owner_pause::credit_pause_drain_selects_all_observed_active_turns
}

fn check_credit_drain_step() {
    let pending = credit_drain_step(CreditDrainState::Clear, CreditInterruptProgress::<u64>::Pending);
    let CreditDrainStep::Continue(state, _) = pending else {
        assert(false);
        return;
    };
    let settled = credit_drain_step(state, CreditInterruptProgress::Settled(17u64));
    let changed = credit_drain_step(state, CreditInterruptProgress::<u64>::TargetChanged);
    let unknown = credit_drain_step(state, CreditInterruptProgress::<u64>::StandingUnconfirmed);
    let ghost retained = settled matches CreditDrainStep::Continue(CreditDrainState::Pending, Some(receipt))
        && receipt == 17;
    assert(retained && changed is TargetChanged && unknown is StandingUnconfirmed); // checks credit_drain_step_rule with owner_pause_client::check_credit_drain_step in owner_pause::credit_pause_drain_keeps_the_first_pending_control
}

fn check_credit_pause_target() {
    proof {
        reveal_strlit("payer");
        reveal_strlit("other payer");
        reveal_strlit("sandbox");
        reveal_strlit("original birth");
    }
    let target = CreditPauseCoordinates {
        payer: "payer", sandbox: "sandbox", created_at: "original birth", generation: 4,
    };
    let observed = CreditPauseSnapshot {
        payer: "payer", sandbox: "sandbox", created_at: "original birth",
        status: SandboxStatus::Active, retired_at: None, generation: Some(4),
        generation_high_water: 4,
    };
    let exact = credit_pause_target_matches(target, Some(observed));
    let wrong_payer = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        payer: "other payer", ..observed
    }));
    let stale = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        generation_high_water: 5, ..observed
    }));
    let rolled = credit_pause_target_matches(target, Some(CreditPauseSnapshot {
        status: SandboxStatus::Pausing, ..observed
    }));
    let absent = credit_pause_target_matches(target, None);
    assert(exact && !wrong_payer && !stale && !rolled && !absent); // checks credit_pause_target_rule with owner_pause_client::check_credit_pause_target in owner_pause::credit_pause_fresh_drain_requires_the_original_active_target
}

fn check_credit_interrupt_target(
    target: CreditInterruptCoordinates<'_>,
    observed: CreditInterruptSnapshot<'_>,
) {
    let accepted = credit_interrupt_target_matches(target, observed);
    let ghost expected = target.payer@ == observed.payer@
        && target.sandbox@ == observed.sandbox@
        && target.agent@ == observed.agent@
        && target.created_at@ == observed.created_at@
        && observed.generation == Some(target.generation)
        && observed.active_turn == Some(target.turn)
        && target.generation > 0 && target.turn > 0;
    assert(accepted == expected); // checks credit_interrupt_target_rule with owner_pause_client::check_credit_interrupt_target in owner_pause::credit_interrupt_matches_exact_agent_generation_and_turn
}

fn check_credit_interrupt_action_target(
    payer: &str, sandbox: &str, action: &CreditStopAction,
    observed: CreditInterruptSnapshot<'_>,
) {
    let accepted = credit_interrupt_action_target_matches(payer, sandbox, action, observed);
    let pause = credit_interrupt_action_target_matches(payer, sandbox, &CreditStopAction::Pause, observed);
    let ghost expected = action matches CreditStopAction::Interrupt {
        agent, agent_created_at, agent_runtime_generation, turn,
    } && payer@ == observed.payer@ && sandbox@ == observed.sandbox@
        && agent.0@ == observed.agent@ && agent_created_at@ == observed.created_at@
        && observed.generation == Some(*agent_runtime_generation)
        && observed.active_turn == Some(*turn)
        && *agent_runtime_generation > 0 && *turn > 0;
    assert(accepted == expected && !pause); // checks credit_interrupt_action_target_rule with owner_pause_client::check_credit_interrupt_action_target in owner_pause::credit_interrupt_action_refuses_pause_and_requires_the_exact_agent
}

fn check_credit_interrupt_retry(
    status: CreditInterruptStatus,
    rejection: Option<CreditInterruptRejection>,
    dispatch_absent: bool,
    lease_absent: bool,
    observation_absent: bool,
    park_absent: bool,
    cutoff_absent: bool,
) {
    let retry = credit_interrupt_retryable(
        status, rejection, dispatch_absent, lease_absent, observation_absent, park_absent, cutoff_absent,
    );
    let ghost refused = rejection matches Some(CreditInterruptRejection::AuthorityRevoked)
        || rejection matches Some(CreditInterruptRejection::QueueTimeout);
    assert(retry == ((status is Failed) && refused && dispatch_absent && lease_absent && observation_absent && park_absent && cutoff_absent)); // checks credit_interrupt_retry_rule with owner_pause_client::check_credit_interrupt_retry in owner_pause::credit_interrupt_retries_only_an_undispatched_refusal
}

fn check_credit_dispatch_route<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation: bool, dispatch: bool, fence: Option<&'a T>, retained: Option<Option<&'a T>>, compare: F,
)
    requires
        (reservation || dispatch) && fence.is_some() && (retained matches Some(Some(_)))
            ==> (compare.requires((retained.unwrap().unwrap(), fence.unwrap()))
                && !(compare.ensures((retained.unwrap().unwrap(), fence.unwrap()), true)
                    && compare.ensures((retained.unwrap().unwrap(), fence.unwrap()), false))),
{
    let route = credit_dispatch_route(reservation, dispatch, fence, retained, compare);
    let ghost correct = match route {
        CreditDispatchRoute::Ordinary => !reservation && !dispatch && fence.is_none() && retained.is_none(),
        CreditDispatchRoute::ReadReservation => (reservation || dispatch || fence.is_some()) && retained.is_none(),
        CreditDispatchRoute::Credit => (reservation || dispatch) && match (retained, fence) {
            (Some(Some(observed)), Some(issued)) => compare.ensures((observed, issued), true),
            _ => false,
        },
        CreditDispatchRoute::Refuse => retained.is_some() && (!(reservation || dispatch) || match (retained, fence) {
            (Some(Some(observed)), Some(issued)) => compare.ensures((observed, issued), false),
            _ => true,
        }),
    };
    assert(correct); // checks credit_dispatch_route_rule with owner_pause_client::check_credit_dispatch_route in owner_pause::credit_dispatch_requires_the_exact_fence
}

fn check_credit_dispatch_write(matched: u64) {
    let recorded = credit_dispatch_write_accepted(matched);
    assert(recorded == (matched == 1)); // checks credit_dispatch_write_rule with owner_pause_client::check_credit_dispatch_write in owner_pause::credit_dispatch_marker_requires_exactly_one_write
}

fn check_credit_pause_cohort(
    payer: &str,
    sandbox: &str,
    members: &[CreditPauseCohortMember<'_>],
    receipts: &[CreditPauseAgentBirth<'_>],
) {
    let decision = credit_pause_cohort(payer, sandbox, members, receipts);
    let ghost all_local = forall|k: int| 0 <= k < members@.len() ==>
        ((#[trigger] members@[k]).payer@, members@[k].sandbox@) == (payer@, sandbox@);
    let ghost all_ready = forall|k: int| 0 <= k < members@.len() ==> (#[trigger] members@[k]).ready;
    let ghost all_present = forall|r: int| 0 <= r < receipts@.len() ==>
        credit_cohort_has_birth(members@, #[trigger] receipts@[r], members@.len() as int);
    let ghost expected = if !all_local {
        CreditPauseCohort::WrongLineage
    } else if !all_ready || !all_present {
        CreditPauseCohort::Pending
    } else {
        CreditPauseCohort::Ready
    };
    assert(decision == expected); // checks credit_pause_cohort_rule with owner_pause_client::check_credit_pause_cohort in owner_pause::credit_pause_cohort_requires_every_agent_and_receipt
}

fn check_revive_credit_preflight(status: SandboxStatus, phase: Option<OpExecPhase>, runtime: bool, pending: bool) {
    let observed = revive_may_write(status, phase, runtime, pending);
    let active = revive_may_write(SandboxStatus::Active, Some(OpExecPhase::Executing), true, true);
    let paused = revive_may_write(SandboxStatus::Paused, None, false, false);
    let pausing = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::Executing), true, false);
    let rollback = revive_may_write(SandboxStatus::Pausing, Some(OpExecPhase::FencingRollback), true, false);
    let pending_pause = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, true);
    let replay = revive_may_write(SandboxStatus::Reviving, Some(OpExecPhase::Executing), false, false);
    let expected = if matches!(status, SandboxStatus::Paused) {
        true
    } else if matches!(status, SandboxStatus::Pausing) {
        runtime && matches!(phase, Some(OpExecPhase::Executing))
    } else if matches!(status, SandboxStatus::Reviving) {
        pending && phase.is_some()
    } else {
        false
    };
    assert(observed == expected && !active && paused && pausing && !rollback && pending_pause && !replay); // checks revive_may_write_rule with owner_pause_client::check_revive_credit_preflight in owner_pause::revive_preflight_keeps_read_only_replay_outside_the_gate
}


/// The same inputs have one answer.
proof fn credit_dispatch_route_has_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation_marker: bool, dispatch_marker: bool, fence: Option<&'a T>, retained: Option<Option<&'a T>>, equal: F, one: CreditDispatchRoute, other: CreditDispatchRoute,
)
    requires
        credit_dispatch_route_one_answer(reservation_marker, dispatch_marker, fence, retained, equal),
        credit_dispatch_route_rule(reservation_marker, dispatch_marker, fence, retained, equal, one),
        credit_dispatch_route_rule(reservation_marker, dispatch_marker, fence, retained, equal, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn credit_interrupt_identity_matches_has_one_answer<'a, D, F: FnOnce(&'a D, &'a D) -> bool>(
    expected: CreditInterruptIdentity<'_>, actual: CreditInterruptIdentity<'_>, facts: CreditInterruptFacts<'_>, saved_dispatch: Option<&'a D>, work_dispatch: Option<&'a D>, dispatch_equal: F, one: bool, other: bool,
)
    requires
        credit_interrupt_dispatch_one_answer(facts, saved_dispatch, work_dispatch, dispatch_equal),
        credit_interrupt_identity_rule(expected, actual, facts, saved_dispatch, work_dispatch, dispatch_equal, one),
        credit_interrupt_identity_rule(expected, actual, facts, saved_dispatch, work_dispatch, dispatch_equal, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn credit_interrupt_candidate_matches_has_one_answer<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    original: &'a R, candidate: &'a R, original_deadline: &str, candidate_deadline: &str, terminal: bool, receipt_equal: F, one: bool, other: bool,
)
    requires
        credit_comparison_one_answer(receipt_equal, (original, candidate)),
        credit_interrupt_candidate_rule(original, candidate, original_deadline, candidate_deadline, terminal, receipt_equal, one),
        credit_interrupt_candidate_rule(original, candidate, original_deadline, candidate_deadline, terminal, receipt_equal, other),
    ensures
        one == other,
{
}
}
