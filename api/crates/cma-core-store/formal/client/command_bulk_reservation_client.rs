use cma_core_store::command_bulk_reservation::rules::*;
use vstd::prelude::*;

verus! {
    fn fallback(code: i32) {
        let supported_fallback = sequential_fallback(BulkFailure::Command(59));
        assert(supported_fallback); // checks bulk_fallback_rule with command_bulk_reservation_client::fallback in command_bulk_reservation::only_incompatible_or_unknown_commands_permit_fallback
        let incompatible = sequential_fallback(BulkFailure::IncompatibleServer);
        assert(incompatible);
        let other = sequential_fallback(BulkFailure::Command(60));
        assert(!other);
        let decision = sequential_fallback(BulkFailure::Command(code));
        assert(decision <==> code == 59);
    }

    fn update(matched: Option<u64>) {
        let applied = one_update(Some(1));
        assert(applied); // checks bulk_update_rule with command_bulk_reservation_client::update in command_bulk_reservation::one_record_is_the_only_valid_guarded_match
        let duplicate = one_update(Some(2));
        assert(!duplicate);
        let result = one_update(matched);
        assert(result <==> matched == Some(1));
    }

    fn first(acked: &[bool]) {
        let missing = first_missing(&[true, false, false]);
        assert(missing == Some(1)); // checks bulk_missing_rule with command_bulk_reservation_client::first in command_bulk_reservation::missing_evidence_uses_the_first_unacknowledged_position
        let complete = first_missing(&[true, true]);
        assert(complete.is_none());
        if let Some(i) = first_missing(acked) {
            assert(0 <= i < acked@.len() && !acked@[i as int]);
            assert(forall |j: int| 0 <= j < i ==> #[trigger] acked@[j]);
        }
    }

    fn seal(matched: Option<u64>) {
        let inserted = claim_sealed(ClaimWrite::Inserted);
        assert(inserted); // checks bulk_claim_rule with command_bulk_reservation_client::seal in command_bulk_reservation::an_absent_or_unmatched_claim_is_never_sealed
        let absent = claim_sealed(ClaimWrite::Absent);
        assert(!absent);
        let result = claim_sealed(ClaimWrite::Updated(matched));
        assert(result <==> matched == Some(1));
    }
}
