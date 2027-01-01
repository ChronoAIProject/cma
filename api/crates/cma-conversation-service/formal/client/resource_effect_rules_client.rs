use cma_conversation_service::resource_effect_rules::*;
use cma_conversation_service::effect_intent_identity::*;
use vstd::prelude::*;

verus! {

pub fn retained_terminal_is_exact() {
    let confirmed = retained_effect_terminal(ProviderOutcome::CommitConfirmed);
    let rejected = retained_effect_terminal(ProviderOutcome::Rejected);
    let pending = retained_effect_terminal(ProviderOutcome::ReconciliationRequired);
    assert(confirmed && rejected && !pending); // checks retained_effect_terminal_rule with retained_terminal_is_exact in resource_effect_rules::terminal_status_is_commit_or_rejection
}

pub fn empty_or_oversized_capture_pages_are_refused() {
    let fits = effect_page_size(17, 17);
    let empty = effect_page_size(17, 0);
    let oversized = effect_page_size(17, 18);
    assert(fits && !empty && !oversized); // checks effect_page_size_rule with empty_or_oversized_capture_pages_are_refused in resource_effect_rules::capture_requires_a_nonempty_bounded_page
}

pub fn ledger_keeps_the_original_sequence() {
    let exact = effect_ledger_position(4, 5);
    let duplicate = effect_ledger_position(4, 4);
    let skipped = effect_ledger_position(4, 6);
    assert(exact && !duplicate && !skipped); // checks effect_ledger_position_rule with ledger_keeps_the_original_sequence in resource_effect_rules::capture_refuses_a_repeated_or_skipped_ordinal
}

pub fn validation_precedes_duplicate_and_capacity() {
    let authority = EffectAuthority { owner: "owner", actor: "actor", target: "sandbox", capability: 2 };
    let receiver = EffectReceiver { kind: 1, instance: "instance", incarnation: "incarnation", boot: "boot" };
    let execution = EffectExecution { command: "cmd", fingerprint: "command hash", dispatch: 17, prompt: "prompt", turn: "turn", agent: "agent", receiver, attempt: 7 };
    let expected = EffectIntent { id: "effect", execution, registration: "registration", grant: EffectGrant::Owner(authority), operation: 2, request: "request", provider_idempotency: Some("provider") };
    let other = EffectIntent { operation: 1, ..expected };
    let old = Some((ProviderOutcome::Submitted, "original"));
    let mismatch = effect_observation_plan(expected, other, ProviderOutcome::Submitted, "original", old, 15, 16);
    let impossible = effect_observation_plan(expected, expected, ProviderOutcome::SubmissionUnknown, "original", None, 0, 16);
    let unchanged = effect_observation_plan(expected, expected, ProviderOutcome::Submitted, "original", old, 15, 16);
    let pending = effect_observation_plan(expected, expected, ProviderOutcome::Submitted, "new", old, 15, 16);
    let terminal = effect_observation_plan(expected, expected, ProviderOutcome::Rejected, "new", old, 15, 16);
    proof { reveal_strlit("original"); reveal_strlit("new"); }
    assert(mismatch is EvidenceMismatch && impossible is EvidenceMismatch && unchanged is Duplicate && pending is Capacity && terminal == EffectObservationPlan::Append { terminal: true }); // checks effect_observation_plan_rule with validation_precedes_duplicate_and_capacity in resource_effect_rules::the_last_slot_keeps_terminal_evidence_and_refusal_precedence
}

pub fn completion_keeps_the_original_failure(error: u64) {
    let terminal = effect_completion::<u64>(Ok(true));
    let waiting = effect_completion::<u64>(Ok(false));
    let failed = effect_completion(Err(error));
    assert(terminal is Terminal && waiting is Unresolved && failed == EffectCompletion::Failed(error)); // checks effect_completion_rule with completion_keeps_the_original_failure in resource_effect_rules::keeps_unresolved_and_failed_observations_distinct
}

}
