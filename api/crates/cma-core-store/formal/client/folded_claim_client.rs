use cma_core_store::operation_claims::rules::{
    claim_insert_collision, committed_claim_selector, folded_claim_decision, ClaimScope,
    FoldedClaimDecision, FoldedClaimEvidence, FoldedOutcome,
};
use vstd::prelude::*;

verus! {
    pub fn only_an_identical_retained_claim_is_replayed(
        recorded: &[u8], fingerprint: &[u8], outcome: u64, expires_at_ms: i64, observed_ns: i128,
    ) {
        let completed = folded_claim_decision(FoldedClaimEvidence {
            schema: Some(1), outcome: FoldedOutcome::Stored(outcome),
            expires_at_ms: Some(expires_at_ms), fingerprint: Some(recorded),
        }, fingerprint, observed_ns);
        let unfinished = folded_claim_decision(FoldedClaimEvidence::<u64> {
            schema: Some(1), outcome: FoldedOutcome::Absent,
            expires_at_ms: Some(expires_at_ms), fingerprint: Some(recorded),
        }, fingerprint, observed_ns);
        let old_schema = folded_claim_decision(FoldedClaimEvidence {
            schema: Some(2), outcome: FoldedOutcome::Stored(outcome),
            expires_at_ms: None, fingerprint: Some(recorded),
        }, fingerprint, observed_ns);
        let unreadable = folded_claim_decision(FoldedClaimEvidence::<u64> {
            schema: Some(1), outcome: FoldedOutcome::Unreadable,
            expires_at_ms: None, fingerprint: Some(recorded),
        }, fingerprint, observed_ns);
        let ghost live = (observed_ns as int) < (expires_at_ms as int) * 1_000_000;
        let ghost wide = recorded@.len() == 32;
        let ghost same = recorded@ == fingerprint@;
        let ghost exact = (completed is Replay) == (live && wide && same)
            && (completed matches FoldedClaimDecision::Replay(found) ==> found == outcome)
            && (completed is FingerprintMismatch) == (live && wide && !same)
            && (unfinished is FingerprintMismatch) == (wide && !same)
            && !(unfinished is Replay) && old_schema is Fallback && unreadable is Fallback;
        assert(exact); // checks folded_claim_decision_rule with folded_claim_client::only_an_identical_retained_claim_is_replayed in operation_claims::folded_claim_replays_only_an_identical_retained_row
    }

    pub fn the_original_completed_row_confirms_a_commit(scope: ClaimScope<'_>, claim_id: &str) {
        let selector = committed_claim_selector(scope, claim_id);
        let ghost every = selector.scope == scope && selector.scope_path@ == "_id"@ && selector.schema == 1
            && selector.schema_path@ == "document_schema_version"@ && selector.owner_path@ == "claim_id"@
            && selector.claim_id@ == claim_id@ && selector.outcome_path@ == "outcome"@
            && selector.outcome_type@ == "binData"@;
        assert(every); // checks committed_claim_selector_rule with folded_claim_client::the_original_completed_row_confirms_a_commit in operation_claims::folded_claim_reads_and_writes_keep_the_ledger_format
    }

    pub fn an_unknown_commit_is_not_a_collision(unknown: bool, duplicate: bool) {
        let collided = claim_insert_collision(unknown, duplicate);
        let owned = claim_insert_collision(false, true);
        let uncertain = claim_insert_collision(true, true);
        assert((collided ==> duplicate && !unknown) && owned && !uncertain); // checks claim_insert_collision_rule with folded_claim_client::an_unknown_commit_is_not_a_collision in operation_claims::folded_claim_insert_reports_only_a_known_duplicate
    }
}
