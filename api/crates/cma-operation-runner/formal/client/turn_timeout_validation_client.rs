use cma_operation_runner::fenced_timeout::turn_timeout_validation_rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_timeout_identifier(value: &str, limit: usize) {
    let valid = timeout_identifier(value, limit);
    let empty = timeout_identifier("", limit);
    let ghost controls = exists |i: int| {
        let scalar = (#[trigger] value@[i]) as u32;
        0 <= i < value@.len() && (scalar < 32 || 127 <= scalar < 160)
    };
    assert(valid == (0 < value.spec_bytes().len() <= limit && !controls) && !empty); // checks timeout_identifier_rule with turn_timeout_validation_client::check_timeout_identifier in fenced_timeout::turn_timeout_validation::stored_text_has_exact_width_and_control_rules
}

pub fn check_timeout_hex(value: &str, width: usize) {
    let valid = timeout_hex(value, width);
    let ghost bytes = value.spec_bytes();
    let ghost grammar = forall |i: int| 0 <= i < bytes.len() ==> (48 <= #[trigger] bytes[i] <= 57
        || 65 <= bytes[i] <= 70 || 97 <= bytes[i] <= 102);
    assert(valid == (bytes.len() == width && grammar)); // checks timeout_hex_rule with turn_timeout_validation_client::check_timeout_hex in fenced_timeout::turn_timeout_validation::stored_text_has_exact_width_and_control_rules
}

pub fn check_retained_turn_binding(binding: &RetainedTurnBinding<'_>, prompt: &str) {
    let valid = retained_turn_binding_valid(binding, prompt);
    let agent = timeout_identifier(binding.agent, 256);
    let cmd = timeout_identifier(binding.command, 256);
    let incarnation = timeout_identifier(binding.creation_key, 256);
    let fingerprint = timeout_hex(binding.creation_fingerprint, 64);
    let boot = timeout_hex(binding.boot, 32);
    let conversation = timeout_identifier(binding.conversation, 1024);
    let ghost exact = agent && cmd && incarnation && fingerprint && boot && conversation
        && binding.generation != 0 && binding.turn != 0 && binding.operation != 0 && binding.prompt@ == prompt@;
    assert(valid == exact); // checks retained_turn_binding_rule with turn_timeout_validation_client::check_retained_turn_binding in fenced_timeout::turn_timeout_validation::binding_needs_exact_prompt_and_all_three_incarnation_fields
}

pub fn check_turn_incarnation(original: (&str, &str, &str), actual: (&str, &str, &str)) {
    let same = turn_incarnation_matches(original, actual);
    assert(same == (original.0@ == actual.0@ && original.1@ == actual.1@ && original.2@ == actual.2@)); // checks turn_incarnation_rule with turn_timeout_validation_client::check_turn_incarnation in fenced_timeout::turn_timeout_validation::binding_needs_exact_prompt_and_all_three_incarnation_fields
}

pub fn check_retained_timeout_armed(disposition: RetainedTimeoutDisposition) {
    let armed = retained_timeout_armed(disposition);
    let dormant = retained_timeout_armed(RetainedTimeoutDisposition::Dormant);
    let terminal = retained_timeout_armed(RetainedTimeoutDisposition::Terminal { committed_at_ms: 42 });
    assert(armed == (disposition is Armed) && !dormant && !terminal); // checks retained_timeout_armed_rule with turn_timeout_validation_client::check_retained_timeout_armed in fenced_timeout::turn_timeout_validation::retained_window_and_terminal_preserve_equality
}

pub fn check_retained_approval_window_check(cause: RetainedTimeoutCause, present: bool) {
    let check = retained_approval_window_check(cause, present);
    let ghost exact = match (cause, present) {
        (RetainedTimeoutCause::ServiceDeadline, true) => check is Invalid,
        (RetainedTimeoutCause::ApprovalBudget, true) => check is Read,
        _ => check is Skip,
    };
    assert(exact); // checks retained_approval_window_check_rule with turn_timeout_validation_client::check_retained_approval_window_check in fenced_timeout::turn_timeout_validation::retained_window_and_terminal_preserve_equality
}

pub fn check_retained_approval_window_matches(retained: (i64, i64), actual: (Option<i64>, Option<i64>), open: bool, armed: bool) {
    let matches = retained_approval_window_matches(retained, actual, open, armed);
    let stale = retained_approval_window_matches((1, 12), (Some(1), Some(13)), true, true);
    let dormant = retained_approval_window_matches((1, 12), (None, None), true, false);
    let ghost exact = (actual.0 is Some ==> actual.0 == Some(retained.0))
        && (actual.1 is Some ==> actual.1 == Some(retained.1))
        && (!open || armed == (actual.1 is Some));
    assert(matches == exact && !stale && dormant); // checks retained_approval_window_matches_rule with turn_timeout_validation_client::check_retained_approval_window_matches in fenced_timeout::turn_timeout_validation::retained_window_and_terminal_preserve_equality
}

pub fn check_retained_timeout_envelope(facts: &RetainedTimeoutEnvelope) {
    let valid = retained_timeout_envelope_valid(facts);
    let ghost terminal = if let RetainedTimeoutDisposition::Terminal { committed_at_ms } = facts.disposition {
        facts.deadline_at_ms <= committed_at_ms && committed_at_ms == facts.observed_at_ms
    } else {
        !(facts.disposition is Terminal)
    };
    let ghost required = (facts.cause is ServiceDeadline || facts.budget_present)
        && (!(facts.disposition is Dormant) || facts.budget_present);
    let ghost exact = facts.version == 1 && facts.uuid_valid && facts.revision > 0
        && facts.revision <= 9_007_199_254_740_991 && facts.waiting_since_ms >= 0
        && facts.deadline_at_ms >= facts.waiting_since_ms && facts.observed_at_ms >= facts.waiting_since_ms
        && required && terminal;
    assert(valid == exact); // checks retained_timeout_envelope_rule with turn_timeout_validation_client::check_retained_timeout_envelope in fenced_timeout::turn_timeout_validation::retained_window_and_terminal_preserve_equality
}

}
