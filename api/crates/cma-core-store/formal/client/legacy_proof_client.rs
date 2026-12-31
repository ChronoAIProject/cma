use cma_core_store::agent_log_reader_rules::LegacyPrefixEvidence;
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

fn agrees() -> (same: bool)
    ensures same,
{
    true
}

fn differs() -> (same: bool)
    ensures !same,
{
    false
}

fn evidence(head: u64, entries: u64) -> (evidence: LegacyPrefixEvidence)
    ensures evidence == (LegacyPrefixEvidence { head, entries, bytes: 9, through: head, history_matches: true, zero_head_hash: false }),
{
    LegacyPrefixEvidence { head, entries, bytes: 9, through: head, history_matches: true, zero_head_hash: false }
}

fn limits() -> (limits: PrefixLimits)
    ensures limits == (PrefixLimits { entries: 8, bytes: 90 }),
{
    PrefixLimits { entries: 8, bytes: 90 }
}

pub fn only_a_current_checkpoint_must_agree() {
    let current = prefix_admission(evidence(4, 4), 2, (4, 2), limits(), true, agrees);
    let changed = prefix_admission(evidence(4, 4), 2, (4, 2), limits(), true, differs);
    let unchecked = prefix_admission(evidence(4, 4), 2, (4, 2), limits(), false, differs);
    let stale = prefix_admission(evidence(4, 4), 2, (5, 3), limits(), true, differs);
    let ahead = prefix_admission(evidence(6, 4), 2, (4, 2), limits(), true, agrees);
    let short = prefix_admission(evidence(4, 3), 2, (5, 3), limits(), true, agrees);
    assert(current is Current && changed is Corrupt && unchecked is Current && stale is Stale && ahead is Ahead && short is Corrupt); // checks legacy_prefix_admission_rule with legacy_proof_client::only_a_current_checkpoint_must_agree in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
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

pub fn a_caller_can_keep_its_disposition() {
    let damaged = quarantines(false, ProofResult::Corrupt);
    let kept = quarantines(true, ProofResult::Corrupt);
    let refused = quarantines(false, ProofResult::Refused);
    assert(damaged && !kept && !refused); // checks legacy_proof_quarantine_rule with legacy_proof_client::a_caller_can_keep_its_disposition in agent_log_legacy_proof::a_stored_prefix_proves_only_its_own_agent_and_rows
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

}
