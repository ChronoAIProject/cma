use cma_core_store::agent_log_storage::legacy_append::rules::append_digest_rule;
use cma_core_store::agent_log_storage::legacy_append::rules::append_digest_answers_once;
use cma_core_store::agent_log_storage::legacy_append::rules::append_carry_source_rule;
use cma_core_store::agent_log_storage::legacy_append::rules::append_carry_source_answers_once;
use cma_core_store::agent_log_storage::legacy_append::rules::append_carry_proof_rule;
use cma_core_store::agent_log_storage::legacy_append::rules::append_carry_proof_answers_once;
use cma_core_store::agent_log_storage::legacy_append::rules::CarriedProof;
use cma_core_store::agent_log_storage::legacy_append::rules::CarriedAgent;
use cma_core_store::agent_log_storage::legacy_append::rules::*;
use vstd::prelude::*;

verus! {

fn stored() -> (proof: Result<Option<u64>, u8>)
    ensures proof == Ok::<Option<u64>, u8>(Some(7)),
{
    Ok(Some(7))
}

fn damaged() -> (proof: Result<Option<u64>, u8>)
    ensures proof == Err::<Option<u64>, u8>(3),
{
    Err(3)
}

pub fn a_moved_head_leaves_the_stored_proof_unread() {
    let kept = carry_source(4, 4, stored);
    let refused = carry_source(4, 4, damaged);
    let moved = carry_source(4, 5, damaged);
    let ghost exact = kept == Ok::<Option<u64>, u8>(Some(7)) && refused == Err::<Option<u64>, u8>(3)
        && moved == Ok::<Option<u64>, u8>(None);
    assert(exact); // checks append_carry_source_rule with legacy_append_client::a_moved_head_leaves_the_stored_proof_unread in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

fn same(left: &u64, right: &u64) -> (equal: bool)
    ensures equal == (*left == *right),
{
    *left == *right
}

fn proof(through: u64, history: &u64) -> (proof: CarriedProof<'_, u64>)
    ensures proof == (CarriedProof { revision: 2, head: 4, through, history }),
{
    CarriedProof { revision: 2, head: 4, through, history }
}

fn holder<'a>(revision: u64, history: &'a u64, conversation: &'a u64) -> (holder: CarriedAgent<'a, u64, u64>)
    ensures holder == (CarriedAgent { revision, head: 4, history, conversation }),
{
    CarriedAgent { revision, head: 4, history, conversation }
}

pub fn a_revision_change_carries_only_the_same_history() {
    let kept = carries_proof(proof(4, &7), holder(2, &7, &9), holder(3, &7, &9), same, same);
    let short = carries_proof(proof(3, &7), holder(2, &7, &9), holder(3, &7, &9), same, same);
    let late = carries_proof(proof(4, &7), holder(5, &7, &9), holder(6, &7, &9), same, same);
    let foreign = carries_proof(proof(4, &8), holder(2, &7, &9), holder(3, &7, &9), same, same);
    let reused = carries_proof(proof(4, &7), holder(2, &7, &9), holder(3, &8, &9), same, same);
    let spoken = carries_proof(proof(4, &7), holder(2, &7, &9), holder(3, &7, &1), same, same);
    assert(kept && !short && !late && !foreign && !reused && !spoken); // checks append_carry_proof_rule with legacy_append_client::a_revision_change_carries_only_the_same_history in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

pub fn an_append_follows_the_retained_head() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
        assert("agent"@[0] != "other"@[0]);
    }
    let first = append_row("agent", "agent", 5, 4, 0);
    let second = append_row("agent", "agent", 6, 4, 1);
    let gap = append_row("agent", "agent", 6, 4, 0);
    let foreign = append_row("other", "agent", 5, 4, 0);
    let last = append_row("agent", "agent", u64::MAX, u64::MAX, 0);
    assert(first && second && !gap && !foreign && !last); // checks append_row_rule with legacy_append_client::an_append_follows_the_retained_head in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

pub fn an_oversized_row_is_refused_before_its_sum() {
    let charged = charge_append(60, 40, 40);
    let oversized = charge_append(60, 41, 40);
    let overflow = charge_append(usize::MAX, 1, 40);
    let both = charge_append(usize::MAX, 41, 40);
    assert(charged == RowCharge::Charged(100) && oversized is Oversized && overflow is Overflow && both is Oversized); // checks append_row_charge_rule with legacy_append_client::an_oversized_row_is_refused_before_its_sum in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

pub fn an_append_fits_with_the_retained_log() {
    let fits = admits_append((6, 60), (2, 30), (8, 90));
    let rows = admits_append((7, 60), (2, 30), (8, 90));
    let bytes = admits_append((6, 61), (2, 30), (8, 90));
    let empty = admits_append((9, 99), (0, 0), (8, 90));
    assert(fits && !rows && !bytes && empty); // checks append_admission_rule with legacy_append_client::an_append_fits_with_the_retained_log in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

pub fn a_new_proof_ends_at_the_last_row() {
    let covered = append_tip(4, 2, 6);
    let uncovered = append_tip(4, 2, 5);
    let overflow = append_tip(u64::MAX, 1, 0);
    assert(covered == AppendTip::Head(6) && uncovered is Uncovered && overflow is Overflow); // checks append_tip_rule with legacy_append_client::a_new_proof_ends_at_the_last_row in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

fn digest(row: &u64) -> (digest: u64)
    ensures digest == *row,
{
    *row
}

pub fn a_proof_keeps_the_digest_of_its_last_row() {
    let row = 7u64;
    let appended = append_digest(Some(&row), 3, digest);
    let retained = append_digest(None::<&u64>, 3, digest);
    assert(appended == 7 && retained == 3); // checks append_digest_rule with legacy_append_client::a_proof_keeps_the_digest_of_its_last_row in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

pub fn reopening_keeps_its_own_room() {
    let fits = reopen_fits((36, 475_712), (100, 1_000_000));
    let rows = reopen_fits((37, 475_712), (100, 1_000_000));
    let bytes = reopen_fits((36, 475_713), (100, 1_000_000));
    assert(fits && !rows && !bytes); // checks append_reopen_rule with legacy_append_client::reopening_keeps_its_own_room in agent_log_legacy_append::an_append_keeps_its_proof_rows_and_room
}

proof fn carry_source_returns_one_answer<P, E, F: FnOnce() -> Result<Option<P>, E>>(
    head: u64,
    next_head: u64,
    parse: F,
    answer: Result<Option<P>, E>,
    alternative: Result<Option<P>, E>,
)
    requires
        append_carry_source_answers_once(head, next_head, parse),
        append_carry_source_rule(head, next_head, parse, answer),
        append_carry_source_rule(head, next_head, parse, alternative),
    ensures
        answer == alternative,
{
}

proof fn carries_proof_returns_one_answer<'a, H, C, G: Fn(&'a H, &'a H) -> bool, D: Fn(&'a C, &'a C) -> bool>(
    proof: &CarriedProof<'a, H>,
    current: &CarriedAgent<'a, H, C>,
    next: &CarriedAgent<'a, H, C>,
    same_history: G,
    same_conversation: D,
    answer: bool,
    alternative: bool,
)
    requires
        append_carry_proof_answers_once(proof, current, next, same_history, same_conversation),
        append_carry_proof_rule(proof, current, next, same_history, same_conversation, answer),
        append_carry_proof_rule(proof, current, next, same_history, same_conversation, alternative),
    ensures
        answer == alternative,
{
}

proof fn append_digest_returns_one_answer<'a, R, D, F: Fn(&'a R) -> D>(
    last: Option<&'a R>,
    retained: D,
    hash: F,
    answer: D,
    alternative: D,
)
    requires
        append_digest_answers_once(last, hash),
        append_digest_rule(last, retained, hash, answer),
        append_digest_rule(last, retained, hash, alternative),
    ensures
        answer == alternative,
{
}

pub fn a_stored_proof_ends_at_the_last_entry(entries: u64, bytes: usize, revision: u64, hash: u8, history: u8)
    requires hash != history, revision != entries,
{
    let record = integrity_record(MeasuredLog { entries, bytes, hash }, revision, history);
    assert(record.head_seq == entries && record.entry_count == entries && record.encoded_bytes == bytes && record.head_hash == hash && record.revision == revision && record.history == history); // checks append_integrity_rule with legacy_append_client::a_stored_proof_ends_at_the_last_entry in agent_log_legacy_append::an_integrity_record_keeps_every_measured_field
}

}
