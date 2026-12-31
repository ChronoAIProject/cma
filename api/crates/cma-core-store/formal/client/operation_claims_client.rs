use cma_core_store::operation_claims::rules::{
    claim_selector, claim_time_elapsed, completion_replay, completion_write, epoch_offset_nanos, outcome_expiry,
    folded_command_claim_enabled, operation_schema_matches, reservation_attempts, reservation_decision,
    reservation_reply, same_bytes, single_write_duplicate_key, ClaimScope, ClaimSelection,
    ClaimSelectorRequest, CompletionEvidence, CompletionReplay, ReservationDecision,
    ReservationEvidence,
};
use cma_types::operation::{OperationReservation, StoreError};
use vstd::prelude::*;

verus! {
    pub fn claim_attempts_include_only_indices_zero_through_two() {
        let attempts = reservation_attempts();
        assert(attempts.start == 0 && attempts.end == 3); // checks reservation_attempts_rule with operation_claims_client::claim_attempts_include_only_indices_zero_through_two in operation_claims::claim_reservation_uses_three_attempts
    }

    pub fn claim_reply_keeps_the_reservation_and_error(
        original: Result<(OperationReservation, bool), StoreError>,
    ) {
        let ghost given = original;
        let reply = reservation_reply(original);
        let acquired = reservation_reply(Ok((OperationReservation::Acquired, true)));
        let waiting = reservation_reply(Ok((OperationReservation::Pending, false)));
        let refused = reservation_reply(Err(StoreError::RevisionConflict { expected: 7, actual: 9 }));
        let ghost expected = match given {
            Ok((reservation, _)) => Ok(reservation),
            Err(error) => Err(error),
        };
        let ghost exact = reply == expected && acquired == Ok(OperationReservation::Acquired)
            && waiting == Ok(OperationReservation::Pending)
            && refused == Err(StoreError::RevisionConflict { expected: 7, actual: 9 });
        assert(exact); // checks reservation_reply_rule with operation_claims_client::claim_reply_keeps_the_reservation_and_error in operation_claims::simple_reservation_keeps_the_original_reply
    }

    pub fn shared_command_ledger_can_fold_reservations() {
        let enabled = folded_command_claim_enabled();
        assert(enabled); // checks folded_command_claim_rule with operation_claims_client::shared_command_ledger_can_fold_reservations in operation_claims::core_store_reports_its_folded_claim_capability
    }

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
        let ghost every = expired is ExpireCompleted
            && (live matches ReservationDecision::MalformedFingerprint { width: 1 })
            && missing is RetryMissing;
        assert(every); // checks reservation_decision_rule with operation_claims_client::completed_expiry_precedes_fingerprint_validation in operation_claims::completed_expiry_precedes_fingerprint_validation
    }

    pub fn current_schema_only(observed: i64) {
        let current = operation_schema_matches(1);
        let previous = operation_schema_matches(0);
        let result = operation_schema_matches(observed);
        assert(result == (observed == 1) && current && !previous); // checks operation_schema_rule with operation_claims_client::current_schema_only in operation_claims::only_current_schema_and_single_write_duplicates_are_accepted
    }

    pub fn duplicate_from_one_write(code: Option<i32>) {
        let accepted = single_write_duplicate_key(Some(11000));
        let other = single_write_duplicate_key(Some(11001));
        let absent = single_write_duplicate_key(None);
        let result = single_write_duplicate_key(code);
        assert(result == (code == Some(11000)) && accepted && !other && !absent); // checks single_write_duplicate_rule with operation_claims_client::duplicate_from_one_write in operation_claims::only_current_schema_and_single_write_duplicates_are_accepted
    }

    pub fn original_completion_inputs(scope: ClaimScope<'_>, owner: &str, fingerprint: &[u8; 32], outcome: u64, expiry: Option<i64>) {
        let result = completion_write(scope, owner, fingerprint, outcome, expiry);
        let overflow = completion_write(scope, owner, fingerprint, outcome, None::<i64>);
        let completed = completion_write(scope, owner, fingerprint, outcome, Some(700i64));
        let ghost exact = (result is Some) == (expiry is Some) && overflow is None
            && completed is Some && completed->0.expires_at == 700
            && (result is Some ==> result->0.scope == scope
                && result->0.scope_path@ == "_id"@ && result->0.schema_path@ == "document_schema_version"@
                && result->0.schema == 1 && result->0.owner_path@ == "claim_id"@
                && result->0.claim_id@ == owner@ && result->0.fingerprint_path@ == "fingerprint"@
                && result->0.fingerprint == fingerprint && result->0.outcome_path@ == "outcome"@
                && result->0.outcome == outcome && result->0.recovery_path@ == "recovery_required"@
                && !result->0.recovery_required && result->0.expiry_path@ == "expires_at"@
                && Some(result->0.expires_at) == expiry);
        assert(exact); // checks completion_write_rule with operation_claims_client::original_completion_inputs in operation_claims::completion_preserves_the_original_claim_and_deadline
    }

    pub fn original_ledger_selector(scope: ClaimScope<'_>, fingerprint: &[u8; 32], now: i64) {
        let held = claim_selector::<i64>(scope, ClaimSelectorRequest::Held);
        let expired = claim_selector(scope, ClaimSelectorRequest::Expire { now });
        let recovery = claim_selector(scope, ClaimSelectorRequest::Recover { fingerprint, now });
        let ghost exact = held.scope == scope && held.scope_path@ == "_id"@
            && held.schema == 1 && held.schema_path@ == "document_schema_version"@
            && held.predicate is Held && expired.scope == scope && recovery.scope == scope
            && (expired.predicate matches ClaimSelection::Expire { outcome_path, outcome_type, expiry_path, before_or_at, now: cutoff }
                && outcome_path@ == "outcome"@ && outcome_type@ == "binData"@
                && expiry_path@ == "expires_at"@ && before_or_at@ == "$lte"@ && cutoff == now)
            && (recovery.predicate matches ClaimSelection::Recover { fingerprint_path, fingerprint: original, outcome_path, recovery_path, lease_path, before_or_at, now: cutoff }
                && original == fingerprint && fingerprint_path@ == "fingerprint"@ && outcome_path@ == "outcome"@
                && recovery_path@ == "recovery_required"@ && lease_path@ == "lease_expires_at"@
                && before_or_at@ == "$lte"@ && cutoff == now);
        assert(exact); // checks claim_selector_rule with operation_claims_client::original_ledger_selector in operation_claims::ledger_selectors_keep_distinct_expiry_and_recovery_authority
    }

    pub fn clock_offset_keeps_its_direction(seconds: u64, nanos: u32) {
        let after = epoch_offset_nanos(Ok((seconds, nanos)));
        let before = epoch_offset_nanos(Err((seconds, nanos)));
        assert(after as int == seconds as int * 1_000_000_000 + nanos as int && before as int == -(after as int)); // checks epoch_offset_rule with operation_claims_client::clock_offset_keeps_its_direction in operation_claims::clock_offset_and_outcome_expiry_keep_their_direction_and_rows
    }

    pub fn only_completed_outcomes_expire() {
        let expiry = outcome_expiry();
        assert(expiry.key.0@ == "expires_at"@ && expiry.key.1 == 1 && expiry.outcome.0@ == "outcome"@ && expiry.outcome.1@ == "$type"@ && expiry.outcome.2@ == "binData"@ && expiry.delay_seconds == 0); // checks outcome_expiry_rule with operation_claims_client::only_completed_outcomes_expire in operation_claims::clock_offset_and_outcome_expiry_keep_their_direction_and_rows
    }
}
