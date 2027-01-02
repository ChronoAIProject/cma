use cma_core_store::operation_rules::restart_pin_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_pin_clock() {
    let valid = pin_clock(45_000);
    assert(valid is Some && valid->Some_0.cutoff == 41_000); // checks restart_pin_clock_rule with restart_pin_rules_client::check_pin_clock in restart_pin_rules::restart_pin_requires_strict_server_time
    assert(valid->Some_0.cutoff_comparison@ == "$gt"@ && valid->Some_0.lease_comparison@ == "$gt"@);
    let overflow = pin_clock(i64::MIN + 3_999);
    assert(overflow is None);
}

pub fn check_pin_effect() {
    let confirmed = pin_effect(true, Some(&9u8), Some(true), 13);
    assert(confirmed == PinEffect::<u8>::Confirm { fence: 13, stream: None }); // checks restart_pin_effect_rule with restart_pin_rules_client::check_pin_effect in restart_pin_rules::restart_pin_preserves_origin_and_clears_stream
    let changed = pin_effect(false, Some(&9u8), Some(true), 13);
    assert(changed is Conflict);
    let stored = pin_effect(true, Some(&9u8), None, 13);
    assert(stored == PinEffect::Decode(&9u8));
}

pub fn check_restart_record_step() {
    let stopped = restart_record_step(false, Some(false), Some(false), Some(false), false, Some(false));
    assert(stopped is Conflict); // checks restart_record_step_rule with restart_pin_rules_client::check_restart_record_step in restart_pin_rules::restart_record_checks_running_before_decoding
    let missing = restart_record_step(true, Some(true), Some(false), None, false, None);
    assert(missing is Corrupt);
    let complete = restart_record_step(true, Some(true), Some(true), Some(true), true, Some(true));
    assert(complete is Stored);
}

pub fn check_predecessor_step() {
    let current = predecessor_step(Some(true), Some(true), Some(true), Some(PredecessorStanding::Present), None);
    assert(current is ReadActive); // checks restart_predecessor_step_rule with restart_pin_rules_client::check_predecessor_step in restart_pin_rules::restart_predecessor_must_qualify_the_current_acceptance
    let absent = predecessor_step(None, None, None, None, None);
    assert(absent is Consistent);
    let bad = predecessor_step(Some(true), Some(false), Some(true), Some(PredecessorStanding::Consistent), Some(true));
    assert(bad is Refused);
}


pub fn check_pin_identity() {
    let expected = PinIdentity {
        operation: "op", origin: 11, writer: 13, sandbox: "s", workspace: "w",
        agent: "a", conversation: Some("c"), effect: "effect",
    };
    let pin = StoredPin {
        operation: "op", write_fence: 12, provenance_fence: 11, sandbox: "s",
        workspace: Some("w"), slot: "a", conversation: "c", effect: "effect",
        attachment_key: "effect", attachment_slot: "a", resume: Some("c"),
        attachment_sealed: true, stream: None, payload_sha256: "digest", computed_sha256: Some("digest"),
    };
    let invalid = pin_identity(expected, StoredPin { stream: Some(0), ..pin });
    assert(!invalid); // checks restart_pin_identity_rule with restart_pin_rules_client::check_pin_identity in restart_pin_rules::restart_pin_binds_all_retained_coordinates
    let valid = pin_identity(expected, pin);
    assert(valid);
}

pub fn check_pin_confirmation() {
    let unknown = pin_confirmation(PinCommit::Unknown(&1u8), &7u8, None, |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(unknown == PinConfirmation::<u8>::ReadMajority(&1u8)); // checks restart_pin_confirmation_rule with restart_pin_rules_client::check_pin_confirmation in restart_pin_rules::restart_pin_requires_commit_or_exact_readback
    let missing = pin_confirmation(PinCommit::Unknown(&1u8), &7u8, Some(None), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(missing is Unconfirmed);
    let different = pin_confirmation(PinCommit::Unknown(&1u8), &7u8, Some(Some(&8u8)), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(different is Unconfirmed);
    let confirmed = pin_confirmation(PinCommit::Unknown(&1u8), &7u8, Some(Some(&7u8)), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(confirmed == PinConfirmation::<u8>::Dispatch(&1u8));

    let unconstrained = |a: &u8, b: &u8| -> (same: bool)
        ensures same ==> *a == *b
    { *a == *b };
    let stored = &7u8;
    let expected = &7u8;
    assert(unconstrained.ensures((stored, expected), true));
    assert(unconstrained.ensures((stored, expected), false));
    assert(!restart_pin_comparison(
        PinCommit::Unknown(&1u8), expected, Some(Some(stored)), unconstrained,
    ));
}

pub fn check_open_matches(agent: &str, conversation: &str) {
    let open = RestartOpen {
        operation: "open", incarnation: Some(2), slot: agent,
        sealed: false, resume: Some(conversation), digest: "digest",
    };
    let unsealed = restart_open_matches(agent, 2, Some(conversation), open);
    assert(!unsealed); // checks restart_open_matches_rule with restart_pin_rules_client::check_open_matches in restart_pin_rules::restart_open_resumes_only_the_exact_conversation
}

pub fn check_open_ledger(agent: &str, conversation: &str, open: RestartOpen<'_>, debt: RestartOpenDebt<'_>) {
    let valid = restart_open_ledger(agent, 2, conversation, Some(open), 1, Some(debt), true);
    assert(!valid); // checks restart_open_ledger_rule with restart_pin_rules_client::check_open_ledger in restart_pin_rules::restart_open_requires_exact_debt
    let absent = restart_open_ledger(agent, 2, conversation, None, 0, None, true);
    assert(absent);
}

pub fn check_work_entry() {
    let stopping = restart_work_entry(true, true);
    assert(!stopping); // checks restart_work_entry_rule with restart_pin_rules_client::check_work_entry in restart_pin_rules::restart_work_entry_refuses_pending_stop
    let executing = restart_work_entry(true, false);
    assert(executing);
}

/// The same inputs have one answer.
proof fn pin_confirmation_has_one_answer<'a, 'row, P, T, F: FnOnce(&'row T, &'row T) -> bool>(
    commit: PinCommit<'a, P>,
    expected: &'row T,
    observed: Option<Option<&'row T>>,
    same: F,
    one: PinConfirmation<'a, P>,
    other: PinConfirmation<'a, P>,
)
    requires
        restart_pin_comparison(commit, expected, observed, same),
        restart_pin_confirmation_rule(commit, expected, observed, same, one),
        restart_pin_confirmation_rule(commit, expected, observed, same, other),
    ensures
        one == other,
{
}

}
