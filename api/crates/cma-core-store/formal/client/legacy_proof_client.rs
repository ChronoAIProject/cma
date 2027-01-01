use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_proof_start_rule;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_proof_start_answers_once;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_proof_quarantine_rule;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_proof_quarantine_answers_once;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_agent_unchanged_rule;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_agent_unchanged_answers_once;
use cma_core_store::agent_log_storage::legacy_proof::rules::same_digest;
use cma_core_store::agent_log_storage::legacy_proof::rules::legacy_same_digest_rule;
use cma_core_store::agent_log_storage::legacy_proof::rules::ProofStart;
use cma_core_store::agent_log_storage::legacy_proof::rules::ProofResult;
use cma_core_store::agent_log_storage::legacy_proof::rules::*;
use vstd::prelude::*;

verus! {

fn stored() -> (proof: Result<Option<u64>, u8>)
    ensures proof == Ok::<Option<u64>, u8>(Some(7)),
{
    Ok(Some(7))
}

fn absent() -> (proof: Result<Option<u64>, u8>)
    ensures proof == Ok::<Option<u64>, u8>(None),
{
    Ok(None)
}

fn damaged() -> (proof: Result<Option<u64>, u8>)
    ensures proof == Err::<Option<u64>, u8>(3),
{
    Err(3)
}

pub fn quarantine_comes_before_the_stored_proof() {
    let quarantined = proof_start(true, 4, damaged);
    let refused = proof_start(false, 4, damaged);
    let found = proof_start(false, 4, stored);
    let empty = proof_start(false, 0, absent);
    let unproved = proof_start(false, 4, absent);
    let ghost exact = quarantined == Ok::<ProofStart<u64>, u8>(ProofStart::Quarantined)
        && refused == Err::<ProofStart<u64>, u8>(3) && found == Ok::<ProofStart<u64>, u8>(ProofStart::Stored(7))
        && empty == Ok::<ProofStart<u64>, u8>(ProofStart::ProbeEmptyLog) && unproved == Ok::<ProofStart<u64>, u8>(ProofStart::Unproved);
    assert(exact); // checks legacy_proof_start_rule with legacy_proof_client::quarantine_comes_before_the_stored_proof in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

fn prefix<'a>(head: u64, entries: u64, bytes: usize, history: &'a [u8], head_hash: &'a [u8]) -> (stored: StoredPrefix<'a>)
    ensures stored == (StoredPrefix { head, entries, bytes, through: head, history, head_hash }),
{
    StoredPrefix { head, entries, bytes, through: head, history, head_hash }
}

fn limits() -> (limits: PrefixLimits)
    ensures limits == (PrefixLimits { entries: 8, bytes: 90 }),
{
    PrefixLimits { entries: 8, bytes: 90 }
}

pub fn only_an_empty_log_has_a_zero_digest(hash: &[u8], zero: &[u8])
    requires hash@.len() == 2, hash@[0] == 0, hash@[1] == 7, forall |i: int| 0 <= i < zero@.len() ==> zero@[i] == 0,
{
    let empty = zero_digest(zero);
    let written = zero_digest(hash);
    assert(empty && !written); // checks legacy_zero_digest_rule with legacy_proof_client::only_an_empty_log_has_a_zero_digest in legacy_prefix_admission::an_empty_log_has_the_zero_digest
}

pub fn a_stored_prefix_has_the_history_of_its_agent(own: [u8; 2], own_row: &[u8], foreign: &[u8], hash: &[u8], zero: &[u8])
    requires own_row@ == own@, foreign@ != own@, hash@.len() == 1, hash@[0] == 7,
        forall |i: int| 0 <= i < zero@.len() ==> zero@[i] == 0,
{
    let history = || -> (held: [u8; 2]) ensures held == own { own };
    let agrees = || -> (same: bool) ensures same { true };
    let differs = || -> (same: bool) ensures !same { false };
    let current = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, agrees);
    let changed = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, differs);
    let unchecked = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (4, 2), limits(), false, differs);
    let stale = prefix_admission(prefix(4, 4, 9, own_row, hash), history, 2, (5, 3), limits(), true, differs);
    let ahead = prefix_admission(prefix(6, 4, 9, own_row, hash), history, 2, (4, 2), limits(), true, agrees);
    let short = prefix_admission(prefix(4, 3, 9, own_row, hash), history, 2, (5, 3), limits(), true, agrees);
    let other = prefix_admission(prefix(4, 4, 9, foreign, hash), history, 2, (4, 2), limits(), true, agrees);
    let empty = prefix_admission(prefix(0, 0, 0, own_row, zero), history, 2, (0, 2), limits(), true, agrees);
    let hashed = prefix_admission(prefix(0, 0, 0, own_row, hash), history, 2, (0, 2), limits(), true, agrees);
    let ghost exact = current is Current && changed is Corrupt && unchecked is Current && stale is Stale
        && ahead is Ahead && short is Corrupt && other is Corrupt && empty is Current && hashed is Corrupt;
    assert(exact); // checks legacy_prefix_admission_rule with legacy_proof_client::a_stored_prefix_has_the_history_of_its_agent in legacy_prefix_admission::a_stored_prefix_is_current_only_for_its_own_agent
}

pub fn the_tail_is_the_exact_stored_row(agent: &str, other: &str, digest: &[u8], changed: &[u8])
    requires agent@ != other@, digest@.len() == changed@.len(), digest@ != changed@,
{
    let own = tail_proved(TailRow { agent, sequence: 4, digest }, agent, 4, digest);
    let foreign = tail_proved(TailRow { agent: other, sequence: 4, digest }, agent, 4, digest);
    let earlier = tail_proved(TailRow { agent, sequence: 3, digest }, agent, 4, digest);
    let rewritten = tail_proved(TailRow { agent, sequence: 4, digest: changed }, agent, 4, digest);
    assert(own && !foreign && !earlier && !rewritten); // checks legacy_tail_row_rule with legacy_proof_client::the_tail_is_the_exact_stored_row in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn no_row_follows_a_proved_head(row: u64) {
    let extra = prefix_outcome(Some(&row), true);
    let proved = prefix_outcome(None::<&u64>, true);
    let unproved = prefix_outcome(None::<&u64>, false);
    assert(extra is Corrupt && proved is Proved && unproved is Unproved); // checks legacy_prefix_outcome_rule with legacy_proof_client::no_row_follows_a_proved_head in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn settlement_needs_the_exact_anchor() {
    let exact = anchor_current(Some((4, 2)), (4, 2));
    let earlier = anchor_current(Some((3, 2)), (4, 2));
    let revised = anchor_current(Some((4, 1)), (4, 2));
    let missing = anchor_current(None, (4, 2));
    assert(exact && !earlier && !revised && !missing); // checks legacy_anchor_current_rule with legacy_proof_client::settlement_needs_the_exact_anchor in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn only_new_damage_is_audited() {
    let fresh = audits_corruption(false, ProofResult::Corrupt);
    let known = audits_corruption(true, ProofResult::Corrupt);
    let refused = audits_corruption(false, ProofResult::Refused);
    assert(fresh && !known && !refused); // checks legacy_corruption_audit_rule with legacy_proof_client::only_new_damage_is_audited in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn an_empty_log_has_no_row(row: u8) {
    let empty = log_is_empty(None::<&u8>);
    let retained = log_is_empty(Some(&row));
    assert(empty && !retained); // checks legacy_empty_log_rule with legacy_proof_client::an_empty_log_has_no_row in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn only_the_named_caller_keeps_its_disposition() {
    let exception = Record { value: 1 };
    let other = Record { value: 2 };
    let damaged = quarantines(&other, &exception, same_record, ProofResult::Corrupt);
    let kept = quarantines(&exception, &exception, same_record, ProofResult::Corrupt);
    let refused = quarantines(&other, &exception, same_record, ProofResult::Refused);
    assert(damaged && !kept && !refused); // checks legacy_proof_quarantine_rule with legacy_proof_client::only_the_named_caller_keeps_its_disposition in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn a_proof_is_used_only_with_bounded_reads() {
    let used = disclosure(true, ProofResult::Proved);
    let hidden = disclosure(false, ProofResult::Proved);
    let fallback = disclosure(true, ProofResult::Unproved);
    let damaged = disclosure(true, ProofResult::Corrupt);
    let ghost exact = used == (Disclosure { summary: true, scan: Some(ScanNote::Avoided) })
        && hidden == (Disclosure { summary: false, scan: None })
        && fallback == (Disclosure { summary: false, scan: Some(ScanNote::Fallback) })
        && damaged == (Disclosure { summary: false, scan: None });
    assert(exact); // checks legacy_proof_disclosure_rule with legacy_proof_client::a_proof_is_used_only_with_bounded_reads in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn a_quarantine_is_counted_only_with_bounded_reads() {
    let counted = notes_quarantine(true, true);
    let unbounded = notes_quarantine(false, true);
    let clean = notes_quarantine(true, false);
    assert(counted && !unbounded && !clean); // checks legacy_quarantine_note_rule with legacy_proof_client::a_quarantine_is_counted_only_with_bounded_reads in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

struct Record {
    value: u64,
}

fn same_record(left: &Record, right: &Record) -> (same: bool)
    ensures same == (left.value == right.value),
{
    left.value == right.value
}

pub fn a_proof_uses_the_unchanged_agent() {
    let agent = Record { value: 1 };
    let other = Record { value: 2 };
    let same = agent_unchanged(&agent, &agent, same_record);
    let changed = agent_unchanged(&other, &agent, same_record);
    assert(same && !changed); // checks legacy_agent_unchanged_rule with legacy_proof_client::a_proof_uses_the_unchanged_agent in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn a_segmented_log_has_its_own_reader(format: u64) {
    let legacy = reads_legacy(None::<&u64>);
    let segmented = reads_legacy(Some(&format));
    assert(legacy && !segmented); // checks legacy_reader_format_rule with legacy_proof_client::a_segmented_log_has_its_own_reader in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

pub fn a_legacy_row_belongs_to_the_unchanged_agent(format: u64) {
    let own = unchanged_legacy(true, None::<&u64>);
    let changed = unchanged_legacy(false, None::<&u64>);
    let segmented = unchanged_legacy(true, Some(&format));
    assert(own && !changed && !segmented); // checks legacy_row_rule with legacy_proof_client::a_legacy_row_belongs_to_the_unchanged_agent in agent_log_legacy_proof::proof_choices_keep_their_order_and_scope
}

proof fn proof_start_returns_one_answer<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    quarantined: bool,
    head: u64,
    parse: F,
    answer: Result<ProofStart<P>, E>,
    alternative: Result<ProofStart<P>, E>,
)
    requires
        legacy_proof_start_answers_once(quarantined, parse),
        legacy_proof_start_rule(quarantined, head, parse, answer),
        legacy_proof_start_rule(quarantined, head, parse, alternative),
    ensures
        answer == alternative,
{
}

proof fn quarantines_returns_one_answer<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    caller: &'a C,
    exception: &'a C,
    equal: F,
    result: ProofResult,
    answer: bool,
    alternative: bool,
)
    requires
        legacy_proof_quarantine_answers_once(caller, exception, equal, result),
        legacy_proof_quarantine_rule(caller, exception, equal, result, answer),
        legacy_proof_quarantine_rule(caller, exception, equal, result, alternative),
    ensures
        answer == alternative,
{
}

proof fn agent_unchanged_returns_one_answer<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    stored: &'a A,
    agent: &'a A,
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        legacy_agent_unchanged_answers_once(stored, agent, equal),
        legacy_agent_unchanged_rule(stored, agent, equal, answer),
        legacy_agent_unchanged_rule(stored, agent, equal, alternative),
    ensures
        answer == alternative,
{
}

pub fn equal_digests_agree_in_every_byte(left: &[u8], copy: &[u8], tail: &[u8], short: &[u8])
    requires left@ == seq![1u8, 2u8], copy@ == seq![1u8, 2u8], tail@ == seq![1u8, 3u8], short@ == seq![1u8],
{
    let equal = same_digest(left, copy);
    let last = same_digest(left, tail);
    let cut = same_digest(left, short);
    proof { assert(left@[1] != tail@[1]); assert(left@.len() != short@.len()); }
    assert(equal && !last && !cut); // checks legacy_same_digest_rule with legacy_proof_client::equal_digests_agree_in_every_byte in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
}

}
