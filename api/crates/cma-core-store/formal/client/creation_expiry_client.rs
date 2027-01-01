use cma_core_store::creation_expiry::rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_failed_linked_scan(epoch: &str, previous: &str) {
    let selected = failed_linked_scan(true, epoch, Some(previous));
    let disabled = failed_linked_scan(false, epoch, Some(previous));
    let ghost exact = disabled is None && (selected matches Some(plan) &&
        plan.epoch@ == epoch@ && plan.after == Some(previous)
        && plan.after_operator@ == "$gt"@
        && plan.hint@ == "creation_terminal_recovery"@ && plan.limit == 32);
    assert(exact); // checks failed_linked_scan_rule with creation_expiry_client::check_failed_linked_scan in creation_expiry::failed_linked_scan_keeps_index_and_cursor
}

pub fn check_expired_unlinked_scan(epoch: &str, deployment: &str) {
    let selected = expired_unlinked_scan(true, deployment, epoch);
    let disabled = expired_unlinked_scan(false, deployment, epoch);
    let ghost exact = disabled is None && (selected matches Some(plan) &&
        plan.deployment@ == deployment@ && plan.epoch@ == epoch@
        && plan.deadline.0@ == "$lte"@ && plan.deadline.1@ == "$lease_until"@
        && plan.deadline.2@ == "$$NOW"@ && plan.limit == 32);
    assert(exact); // checks expired_unlinked_scan_rule with creation_expiry_client::check_expired_unlinked_scan in creation_expiry::expired_scan_uses_the_database_clock_inclusively
}

pub fn check_creation_expiry_coordinates(owner: &str) {
    let id: &[u8] = &[b'a'; 64];
    let generation: &[u8] = &[b'1'; 32];
    let short: &[u8] = &[b'1'; 31];
    let valid = creation_expiry_coordinates(owner, id, generation);
    let invalid = creation_expiry_coordinates(owner, id, short);
    let ghost exact = (valid <==> owner@.len() != 0) && !invalid;
    assert(exact); // checks creation_expiry_coordinates_rule with creation_expiry_client::check_creation_expiry_coordinates in creation_expiry::expiry_coordinates_require_exact_widths
}

pub fn check_failed_creation_evidence(owner: &str) {
    proof { reveal_strlit("epoch"); reveal_strlit("previous"); }
    let id: &[u8] = &[b'a'; 64];
    let generation: &[u8] = &[b'1'; 32];
    let candidate = failed_creation_evidence(owner, id, generation, "epoch", "epoch");
    let stale = failed_creation_evidence(owner, id, generation, "epoch", "previous");
    let ghost exact = (candidate <==> owner@.len() != 0) && !stale;
    assert(exact); // checks failed_creation_evidence_rule with creation_expiry_client::check_failed_creation_evidence in creation_expiry::linked_failure_requires_the_live_epoch
}

pub fn check_expired_creation_identity(id: &str, record: &str, generation: &str)
    requires
        record.spec_bytes() =~= Seq::new(64, |i: int| b'a'),
        generation.spec_bytes() =~= Seq::new(32, |i: int| b'1'),
{
    proof { reveal_strlit("owner"); }
    let selected = expired_creation_identity(Some(id), Some("owner"), Some(record), Some(generation));
    let absent = expired_creation_identity(None, Some("owner"), Some(record), Some(generation));
    let ghost exact = (absent is None) && (selected matches Some(row) &&
        row.id@ == id@ && row.owner@ == "owner"@ && row.identity@ == record@
        && row.generation@ == generation@);
    assert(exact); // checks expired_creation_identity_rule with creation_expiry_client::check_expired_creation_identity in creation_expiry::expired_cas_preserves_the_scan_identity
}

pub fn check_failed_creation_scan_complete() {
    let last = failed_creation_scan_complete(31);
    let full = failed_creation_scan_complete(32);
    let ghost exact = last && !full;
    assert(exact); // checks failed_creation_scan_complete_rule with creation_expiry_client::check_failed_creation_scan_complete in creation_expiry::full_pages_keep_the_continuation
}

pub fn check_expired_creation_settled(count: u64) {
    let reported = expired_creation_settled(count);
    let matched = expired_creation_settled(1);
    let unmatched = expired_creation_settled(0);
    let ghost exact = matched && !unmatched && (reported <==> count == 1);
    assert(exact); // checks expired_creation_settled_rule with creation_expiry_client::check_expired_creation_settled in creation_expiry::only_one_match_reports_settlement
}

}
