use cma_core_store::sandbox_storage::reopen_history::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_reopen_history_indexes() {
    let indexes = reopen_history_indexes();
    let ghost exact = indexes@[0].keys@[1].0@ == "retained_reopen_receipt.key_sha256"@
        && indexes@[1].keys@[1].1 == -1 && indexes@[0].unique && indexes@[1].unique;
    assert(exact); // checks reopen_history_indexes_rule with reopen_history_client::check_reopen_history_indexes in reopen_history::receipt_indexes_are_unique_and_partial
}

pub fn check_reopen_last_sequence() {
    let first = reopen_last_sequence(StoredSequence::Long(0));
    let widest = reopen_last_sequence(StoredSequence::Long(i64::MAX));
    let negative = reopen_last_sequence(StoredSequence::Long(-1));
    let absent = reopen_last_sequence(StoredSequence::Absent);
    let other = reopen_last_sequence(StoredSequence::Other);
    assert(first == Some(0u64) && widest == Some(9_223_372_036_854_775_807u64) && negative is None && absent is None && other is None); // checks reopen_last_sequence_rule with reopen_history_client::check_reopen_last_sequence in reopen_history::the_last_sequence_is_a_stored_int64
}

pub fn check_reopen_event_sequence() {
    let own = reopen_event_sequence(StoredSequence::Long(7), 7);
    let foreign = reopen_event_sequence(StoredSequence::Long(8), 7);
    let wrapped = reopen_event_sequence(StoredSequence::Long(-1), u64::MAX);
    let absent = reopen_event_sequence(StoredSequence::Absent, 7);
    let other = reopen_event_sequence(StoredSequence::Other, 7);
    assert(own == Some(7i64) && foreign is None && wrapped is None && absent is None && other is None); // checks reopen_event_sequence_rule with reopen_history_client::check_reopen_event_sequence in reopen_history::a_receipt_names_the_event_that_holds_it
}

pub fn check_reopen_original_reader() {
    let suspended = reopen_original_reader(Some(&7u64));
    let idle = reopen_original_reader::<u64>(None);
    assert(suspended is Suspended && idle is Idle); // checks reopen_original_reader_rule with reopen_history_client::check_reopen_original_reader in reopen_history::a_stored_suspended_receipt_is_read_first
}

pub fn check_reopen_original_check() {
    let numbered = reopen_original_check(Some(4), StoredSequence::Other);
    let alone = reopen_original_check(None, StoredSequence::Absent);
    let later = reopen_original_check(None, StoredSequence::Long(7));
    let zero = reopen_original_check(None, StoredSequence::Long(0));
    let other = reopen_original_check(None, StoredSequence::Other);
    assert(numbered is Complete && alone is Complete && later == OriginalCheck::Later(7) && zero is Invalid && other is Invalid); // checks reopen_original_check_rule with reopen_history_client::check_reopen_original_check in reopen_history::an_older_original_follows_its_positive_pointer
}

pub fn check_reopen_later_idle_receipt() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let first = HistoryPosition { key: "a", expected: 4, accepted: 5 };
    let repeat = HistoryPosition { key: "b", expected: 6, accepted: 7 };
    let idle = reopen_later_idle_receipt(first, ReceiptSource::Idle { numbered: Some(3) }, repeat);
    let suspended = reopen_later_idle_receipt(first, ReceiptSource::Suspended { event: 9 }, repeat);
    let early = reopen_later_idle_receipt(first, ReceiptSource::Idle { numbered: Some(3) }, HistoryPosition { expected: 5, ..repeat });
    assert(idle && !suspended && !early); // checks reopen_later_idle_receipt_rule with reopen_history_client::check_reopen_later_idle_receipt in reopen_history::the_idle_pointer_never_leads_to_a_suspended_receipt
}

pub fn check_reopen_history_after(key: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let first = HistoryPosition { key: "a", expected: 4, accepted: 5 };
    let valid = reopen_history_after(first, HistoryPosition { key: "b", expected: 6, accepted: 7 });
    let equal = reopen_history_after(first, HistoryPosition { key, expected: 5, accepted: 6 });
    let reused = reopen_history_after(first, HistoryPosition { key: "a", expected: 6, accepted: 7 });
    let ghost exact = valid && !equal && !reused;
    assert(exact); // checks reopen_history_after_rule with reopen_history_client::check_reopen_history_after in reopen_history::repeat_requires_a_distinct_key_and_later_revision
}

pub fn check_reopen_replay_plan(requested: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c"); }
    let first = HistoryPosition { key: "a", expected: 4, accepted: 5 };
    let last = HistoryPosition { key: "c", expected: 9, accepted: 10 };
    let original = reopen_replay_plan(Some(first), Some(last), Some("a"));
    let newest = reopen_replay_plan(Some(first), Some(last), Some("c"));
    let lookup = reopen_replay_plan(Some(first), Some(last), Some("b"));
    let corrupt = reopen_replay_plan(Some(first), Some(first), Some(requested));
    let orphan = reopen_replay_plan(None, Some(last), Some("c"));
    let empty = reopen_replay_plan(None, None, Some(requested));
    let ghost between = lookup matches Ok(plan)
        && (plan.route matches ReplayRoute::Indexed { key, after, before } && key@ == "b"@ && after == 5 && before == 10);
    let ghost exact = (original matches Ok(plan) && plan.route is Original && plan.latest_revision == Some(10u64))
        && (newest matches Ok(plan) && plan.route is Latest)
        && between && corrupt is Err && orphan is Err
        && (empty matches Ok(plan) && plan.route is NoMatch && plan.latest_revision is None);
    assert(exact); // checks reopen_replay_plan_rule with reopen_history_client::check_reopen_replay_plan in reopen_history::replay_prefers_original_then_latest_then_index
}

pub fn check_reopen_replay_release() {
    let idle = reopen_replay_release(Some((ReceiptSource::Idle { numbered: None }, 7u64)));
    let suspended = reopen_replay_release(Some((ReceiptSource::Suspended { event: 3 }, 8u64)));
    let nothing = reopen_replay_release::<u64>(None);
    assert(idle == ReplayRelease::Ready(7u64) && suspended == ReplayRelease::AfterPersonalPolicy(8u64) && nothing is Nothing); // checks reopen_replay_release_rule with reopen_history_client::check_reopen_replay_release in reopen_history::a_suspended_receipt_waits_for_the_personal_policy
}

pub fn check_reopen_intermediate_receipt(key: &str) {
    let row = HistoryPosition { key, expected: 6, accepted: 7 };
    let valid = reopen_intermediate_receipt(key, row, 5, 8);
    let too_early = reopen_intermediate_receipt(key, row, 6, 8);
    let too_late = reopen_intermediate_receipt(key, row, 5, 7);
    let ghost exact = valid && !too_early && !too_late;
    assert(exact); // checks reopen_intermediate_receipt_rule with reopen_history_client::check_reopen_intermediate_receipt in reopen_history::intermediate_receipts_exclude_both_endpoints
}

pub fn check_reopen_history_event(id: &str, stamp: &str) {
    let event = HistoryEvent { sandbox: id, sequence: 1, appended_at: stamp, transition: Some(("failed", "reviving")) };
    let idle = ReceiptSource::Idle { numbered: None };
    let valid = reopen_history_event(event, idle, id, 1, stamp);
    let missing = reopen_history_event(event, idle, id, 0, stamp);
    let named = reopen_history_event(event, ReceiptSource::Suspended { event: 1 }, id, 1, stamp);
    let foreign = reopen_history_event(event, ReceiptSource::Suspended { event: 2 }, id, 1, stamp);
    let ghost exact = valid && !missing && named && !foreign;
    assert(exact); // checks reopen_history_event_rule with reopen_history_client::check_reopen_history_event in reopen_history::receipt_transition_stays_inside_parent_history
}

pub fn check_reopen_history_fence() {
    let old = ReceiptSource::Idle { numbered: None };
    let historical = reopen_history_fence(old, 7, StoredSequence::Long(8), None);
    let dangling = reopen_history_fence(old, 7, StoredSequence::Long(7), None);
    let numbered = reopen_history_fence(ReceiptSource::Idle { numbered: Some(4) }, 7, StoredSequence::Long(7), Some(4));
    let mixed = reopen_history_fence(ReceiptSource::Suspended { event: 7 }, 7, StoredSequence::Absent, Some(4));
    let suspended = reopen_history_fence(ReceiptSource::Suspended { event: 7 }, 7, StoredSequence::Absent, None);
    let ghost exact = historical && !dangling && numbered && !mixed && suspended;
    assert(exact); // checks reopen_history_fence_rule with reopen_history_client::check_reopen_history_fence in reopen_history::idle_pointer_and_suspended_receipt_have_distinct_fences
}

// A receipt without any equality of its own. Only the comparison that is passed in says when two of them are equal.
pub struct StoredReceipt { pub event: u64 }

fn same_event(left: &StoredReceipt, right: &StoredReceipt) -> (same: bool)
    ensures same == (left.event == right.event),
{
    left.event == right.event
}

pub fn check_reopen_event_receipt_exact(expected: &StoredReceipt, other: &StoredReceipt)
    requires expected.event != other.event,
{
    let same = reopen_event_receipt_exact(Some(expected), expected, same_event);
    let changed = reopen_event_receipt_exact(Some(other), expected, same_event);
    let missing = reopen_event_receipt_exact(None, expected, |left: &StoredReceipt, right: &StoredReceipt| -> bool requires false, { true });
    assert(same && !changed && !missing); // checks reopen_event_receipt_exact_rule with reopen_history_client::check_reopen_event_receipt_exact in reopen_history::only_the_equal_stored_receipt_confirms_a_reopening
}

/// The same stored receipt has one answer.
proof fn a_stored_receipt_has_one_answer<'a, T, Equal: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>, expected: &'a T, equal: Equal, one: bool, other: bool,
)
    requires
        stored_receipt_answers(stored, expected, equal),
        reopen_event_receipt_exact_rule(stored, expected, equal, one),
        reopen_event_receipt_exact_rule(stored, expected, equal, other),
    ensures
        one == other,
{
}

pub fn check_reopen_receipt_source(fence: u64, seq: u64) {
    let idle = reopen_receipt_source(&Receipt::<u64, u64>::Idle(fence),
        |held: &u64| -> (out: Option<u64>) ensures out == Some(*held), { Some(*held) },
        |held: &u64| -> (out: u64) requires false, { 0 });
    let older = reopen_receipt_source(&Receipt::<u64, u64>::Idle(fence),
        |held: &u64| -> (out: Option<u64>) ensures out is None, { None },
        |held: &u64| -> (out: u64) requires false, { 0 });
    let suspended = reopen_receipt_source(&Receipt::<u64, u64>::Suspended(seq),
        |held: &u64| -> (out: Option<u64>) requires false, { None },
        |held: &u64| -> (out: u64) ensures out == *held, { *held });
    let ghost exact = idle == ReceiptSource::Idle { numbered: Some(fence) }
        && older == ReceiptSource::Idle { numbered: None } && suspended == ReceiptSource::Suspended { event: seq };
    assert(exact); // checks reopen_receipt_source_rule with reopen_history_client::check_reopen_receipt_source in reopen_history::the_kind_of_a_receipt_decides_its_evidence
}

pub fn check_reopen_sourced_receipt(held: u64) {
    let idle = reopen_sourced_receipt(Receipt::<u64, u64>::Idle(held),
        |held: &u64| -> (out: Option<u64>) ensures out == Some(*held), { Some(*held) },
        |held: &u64| -> (out: u64) requires false, { 0 },
        |held: u64| -> (out: (bool, u64)) ensures out == (true, held), { (true, held) },
        |held: u64| -> (out: (bool, u64)) requires false, { (false, held) });
    let suspended = reopen_sourced_receipt(Receipt::<u64, u64>::Suspended(held),
        |held: &u64| -> (out: Option<u64>) requires false, { None },
        |held: &u64| -> (out: u64) ensures out == *held, { *held },
        |held: u64| -> (out: (bool, u64)) requires false, { (true, held) },
        |held: u64| -> (out: (bool, u64)) ensures out == (false, held), { (false, held) });
    let ghost exact = idle == (ReceiptSource::Idle { numbered: Some(held) }, (true, held))
        && suspended == (ReceiptSource::Suspended { event: held }, (false, held));
    assert(exact); // checks reopen_sourced_receipt_rule with reopen_history_client::check_reopen_sourced_receipt in reopen_history::a_receipt_is_released_by_its_own_kind
}

/// The same receipt has one source.
proof fn a_receipt_has_one_source<I, S, N: FnOnce(&I) -> Option<u64>, E: FnOnce(&S) -> u64>(
    receipt: &Receipt<I, S>, numbered: N, event: E, one: ReceiptSource, other: ReceiptSource,
)
    requires
        receipt_evidence_answers(receipt, numbered, event),
        reopen_receipt_source_rule(receipt, numbered, event, one),
        reopen_receipt_source_rule(receipt, numbered, event, other),
    ensures
        one == other,
{
}

/// The same receipt has one source and one replay.
proof fn a_sourced_receipt_has_one_answer<I, S, R, N: FnOnce(&I) -> Option<u64>, E: FnOnce(&S) -> u64, F: FnOnce(I) -> R, G: FnOnce(S) -> R>(
    receipt: Receipt<I, S>, numbered: N, event: E, idle: F, suspended: G, one: (ReceiptSource, R), other: (ReceiptSource, R),
)
    requires
        receipt_evidence_answers(&receipt, numbered, event),
        receipt_replay_answers(receipt, idle, suspended),
        reopen_sourced_receipt_rule(receipt, numbered, event, idle, suspended, one),
        reopen_sourced_receipt_rule(receipt, numbered, event, idle, suspended, other),
    ensures
        one == other,
{
}

}
