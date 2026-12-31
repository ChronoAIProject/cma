use cma_core_store::operation_claims::rules::{
    claim_time_elapsed, reservation_decision, ReservationDecision, ReservationEvidence,
    completion_replay, same_bytes, CompletionEvidence, CompletionReplay,
};
use vstd::prelude::*;

verus! {
    pub fn completion_compares_every_outcome_byte(left: &[u8], right: &[u8], single: &[u8], empty: &[u8])
        requires single@ == seq![7u8], empty@ == Seq::<u8>::empty(),
    {
        let matches = same_bytes(left, right);
        let same = same_bytes(left, left);
        let wrong_width = same_bytes(single, empty);
        assert(single@.len() == 1 && empty@.len() == 0);
        assert(matches == (left@ == right@) && same && !wrong_width); // checks outcome_bytes_rule with operation_claims_client::completion_compares_every_outcome_byte in operation_claims::full_outcome_bytes_are_compared
    }

    pub fn lost_acknowledgement_order(
        stored: Option<CompletionEvidence<'_>>,
        owner: &str,
        fingerprint: &[u8],
        outcome: &[u8],
    ) {
        let ghost original = stored;
        let ghost has_owner = original matches Some(row) && row.owner matches Some(id) && id@ == owner@;
        let ghost has_fingerprint = original matches Some(row)
            && row.fingerprint@.len() == 32 && row.fingerprint@ == fingerprint@;
        let ghost has_outcome = original matches Some(row)
            && row.outcome matches Some(held) && held@ == outcome@;
        let ghost wrong_width = original matches Some(row) && row.fingerprint@.len() != 32;
        let ghost original_width = if original is Some { original->0.fingerprint@.len() } else { 0 };
        let replay = completion_replay(stored, owner, fingerprint, outcome);
        let absent = completion_replay(None, owner, fingerprint, outcome);
        let replaced = completion_replay(Some(CompletionEvidence {
            owner: None, fingerprint: &[7u8], outcome: Some(outcome),
        }), owner, fingerprint, outcome);
        let malformed = completion_replay(Some(CompletionEvidence {
            owner: Some(owner), fingerprint: &[7u8], outcome: Some(outcome),
        }), owner, fingerprint, outcome);
        let ghost exact = (replay is Confirmed) == (has_owner && has_fingerprint && has_outcome)
            && (match replay {
                CompletionReplay::MalformedFingerprint { width } => width == original_width,
                _ => true,
            })
            && (replay is MalformedFingerprint) == (has_owner && wrong_width)
            && absent is Missing && replaced is Replaced
            && (malformed matches CompletionReplay::MalformedFingerprint { width: 1 });
        assert(exact); // checks completion_replay_rule with operation_claims_client::lost_acknowledgement_order in operation_claims::losing_the_write_acknowledgement_requires_exact_stored_receipt
    }

    pub fn compare_the_full_clock_read(deadline_ms: i64, observed_ns: i128) {
        let elapsed = claim_time_elapsed(deadline_ms, observed_ns);
        let at = claim_time_elapsed(-1, -1_000_000);
        let before = claim_time_elapsed(-1, -1_000_001);
        let ghost exact = elapsed == ((deadline_ms as int) * 1_000_000 <= observed_ns as int) && at && !before;
        assert(exact); // checks claim_time_elapsed_rule with operation_claims_client::compare_the_full_clock_read in operation_claims::reservation_keeps_submillisecond_time
    }

    pub fn completed_expiry_precedes_fingerprint_validation(fingerprint: &[u8], observed_ns: i128) {
        let expired = reservation_decision(Some(ReservationEvidence {
            fingerprint: &[7u8], outcome: Some(100u64), expires_at_ms: Some(0),
            lease_expires_at_ms: None, recovery_required: true,
        }), fingerprint, 0);
        let live = reservation_decision(Some(ReservationEvidence {
            fingerprint: &[7u8], outcome: Some(100u64), expires_at_ms: Some(0),
            lease_expires_at_ms: None, recovery_required: true,
        }), fingerprint, -1);
        let missing = reservation_decision::<u64>(None, fingerprint, observed_ns);
        assert(expired is ExpireCompleted
            && (live matches ReservationDecision::MalformedFingerprint { width: 1 })
            && missing is RetryMissing); // checks reservation_decision_rule with operation_claims_client::completed_expiry_precedes_fingerprint_validation in operation_claims::completed_expiry_precedes_fingerprint_validation
    }
}
