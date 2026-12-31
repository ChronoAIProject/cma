use cma_core_store::sandbox_storage::exclusive_sessions::claim::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn a_renewal_keeps_the_leased_identity(requested: ClaimIdentity<'_>, lease: PreviousClaim<'_>) {
        let first = exclusive_claim_request(requested, None, 1u8, 2u8);
        let renewed = exclusive_claim_request(requested, Some(lease), 1u8, 2u8);
        let ghost accepted = first == Ok::<(), u8>(()) && lease.valid && lease.identity.sandbox@ == requested.sandbox@
            && lease.identity.session@ == requested.session@ && lease.identity.runtime@ == requested.runtime@
            && (lease.identity.boot is Some) == (requested.boot is Some)
            && (requested.boot matches Some(boot) ==> lease.identity.boot->0@ == boot@);
        let ghost exact = (renewed == Ok::<(), u8>(())) == accepted && first != Err::<(), u8>(2)
            && (first == Err::<(), u8>(1) ==> renewed == first) && (first is Ok && !accepted ==> renewed == Err::<(), u8>(2));
        assert(exact); // checks exclusive_claim_request_rule with exclusive_claim_client::a_renewal_keeps_the_leased_identity in exclusive_claim::a_claim_needs_a_bounded_target_and_the_leased_identity
    }

    pub fn only_a_retryable_end_is_tried_again(lease: u64) {
        let committed = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Sent(lease, CommitResolution::Committed), 9u8);
        let retried = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Sent(lease, CommitResolution::Retry(3)), 9u8);
        let unknown = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Sent(lease, CommitResolution::Unknown(3)), 9u8);
        let failed = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Sent(lease, CommitResolution::Failed(3)), 9u8);
        let refused = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Refused(4), 9u8);
        let transient = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Driver { transient: true }, 9u8);
        let driver = exclusive_claim_step(ClaimEnd::<u64, u8, u32>::Driver { transient: false }, 9u8);
        let ghost ended = committed == ClaimStep::<u64, u8>::Finished(Ok(lease)) && refused == ClaimStep::<u64, u8>::Finished(Err(4))
            && unknown == ClaimStep::<u64, u8>::Finished(Err(9)) && failed == unknown && driver == unknown;
        assert(ended && retried is Again && transient is Again); // checks exclusive_claim_step_rule with exclusive_claim_client::only_a_retryable_end_is_tried_again in exclusive_claim::only_a_retryable_end_repeats_the_claim
    }

    pub fn the_pause_doubles_and_ends(late: usize)
        requires late >= 8,
    {
        let first = exclusive_claim_pause(0);
        let third = exclusive_claim_pause(2);
        let last = exclusive_claim_pause(7);
        let ended = exclusive_claim_pause(late);
        assert(1u64 << 0u64 == 1 && 1u64 << 2u64 == 4 && 1u64 << 5u64 == 32) by (bit_vector);
        assert(first == Some(1u64) && third == Some(4u64) && last == Some(32u64) && ended is None); // checks exclusive_claim_pause_rule with exclusive_claim_client::the_pause_doubles_and_ends in exclusive_claim::a_claim_has_eight_attempts_with_growing_pauses
    }
}
