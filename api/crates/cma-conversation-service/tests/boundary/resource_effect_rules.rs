use cma_conversation_service::resource_effect_rules::*;
use cma_conversation_service::effect_intent_identity::*;

#[test]
fn terminal_status_is_commit_or_rejection() {
    assert!(retained_effect_terminal(ProviderOutcome::CommitConfirmed));
    assert!(retained_effect_terminal(ProviderOutcome::Rejected));
    assert!(!retained_effect_terminal(ProviderOutcome::Submitted));
}

#[test]
fn capture_requires_a_nonempty_bounded_page() {
    assert!(!effect_page_size(17, 0));
    assert!(effect_page_size(17, 17));
    assert!(!effect_page_size(17, 18));
}

#[test]
fn capture_refuses_a_repeated_or_skipped_ordinal() {
    assert!(effect_ledger_position(17, 18));
    assert!(!effect_ledger_position(17, 17));
    assert!(!effect_ledger_position(17, 19));
}

#[test]
fn the_last_slot_keeps_terminal_evidence_and_refusal_precedence() {
    let authority = EffectAuthority { owner: "owner", actor: "actor", target: "sandbox", capability: 2 };
    let receiver = EffectReceiver { kind: 1, instance: "instance", incarnation: "incarnation", boot: "boot" };
    let execution = EffectExecution { command: "cmd", fingerprint: "command hash", dispatch: 17, prompt: "prompt", turn: "turn", agent: "agent", receiver, attempt: 7 };
    let expected = EffectIntent { id: "effect", execution, registration: "registration", grant: EffectGrant::Owner(authority), operation: 2, request: "request", provider_idempotency: Some("provider") };
    let other = EffectIntent { operation: 1, ..expected };
    let observed = Some((ProviderOutcome::Submitted, "retained"));
    assert_eq!(effect_observation_plan(expected, other, ProviderOutcome::Submitted, "retained", observed, 15, 16), EffectObservationPlan::EvidenceMismatch);
    assert_eq!(effect_observation_plan(expected, expected, ProviderOutcome::SubmissionUnknown, "new", observed, 14, 16), EffectObservationPlan::EvidenceMismatch);
    assert_eq!(effect_observation_plan(expected, expected, ProviderOutcome::Submitted, "retained", observed, 15, 16), EffectObservationPlan::Duplicate);
    assert_eq!(effect_observation_plan(expected, expected, ProviderOutcome::Submitted, "new", observed, 15, 16), EffectObservationPlan::Capacity);
    assert_eq!(effect_observation_plan(expected, expected, ProviderOutcome::Rejected, "new", observed, 15, 16), EffectObservationPlan::Append { terminal: true });
}

#[test]
fn keeps_unresolved_and_failed_observations_distinct() {
    assert_eq!(effect_completion::<u64>(Ok(true)), EffectCompletion::Terminal);
    assert_eq!(effect_completion::<u64>(Ok(false)), EffectCompletion::Unresolved);
    assert_eq!(effect_completion(Err(91u64)), EffectCompletion::Failed(91));
}

#[test]
fn only_the_exact_registration_can_return_its_execution_ticket() {
    let other = effect_ledger_capture("wanted", "other", Some(Some(19u64)));
    let read = effect_ledger_capture::<u64>("wanted", "wanted", None);
    let denied = effect_ledger_capture::<u64>("wanted", "wanted", Some(None));
    let present = effect_ledger_capture("wanted", "wanted", Some(Some(23u64)));
    assert!(other == EffectCapture::EvidenceMismatch && read == EffectCapture::ObservePermit
        && denied == EffectCapture::EvidenceMismatch && present == EffectCapture::Use(23));
}

#[test]
fn a_duplicate_at_any_position_and_a_bad_ordinal_both_refuse() {
    let seen = ["first".to_owned(), "middle".to_owned(), "last".to_owned()];
    let fresh = effect_ledger_step(3, 4, &seen, "new");
    let first = effect_ledger_step(3, 4, &seen, "first");
    let middle = effect_ledger_step(3, 4, &seen, "middle");
    let last = effect_ledger_step(3, 4, &seen, "last");
    let skipped = effect_ledger_step(3, 5, &seen, "new");
    assert!(fresh && !first && !middle && !last && !skipped);
}
