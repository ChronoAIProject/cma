use cma_core_store::operation_rules::retry_observations::control_retry_observed_hash;
use vstd::prelude::*;

verus! {

fn retained_retry_requires_both_decoded_digests() {
    let digest = [3u8];
    let raw = [7u8];
    let other = [8u8];
    let exact = control_retry_observed_hash::<u8>(Ok(&digest), &digest, Ok(&raw), &raw, 9, 9);
    let wrong = control_retry_observed_hash::<u8>(Ok(&digest), &digest, Ok(&other), &raw, 9, 9);
    let malformed = control_retry_observed_hash::<u8>(Err(3), &digest, Ok(&raw), &raw, 9, 9);
    let no_head = control_retry_observed_hash::<u8>(Ok(&digest), &digest, Err(7), &raw, 9, 9);
    let stale = control_retry_observed_hash::<u8>(Ok(&digest), &digest, Ok(&raw), &raw, 8, 9);
    assert(exact && !wrong && !malformed && !no_head && !stale); // checks control_retry_observed_hash_result with retry_observations_client::retained_retry_requires_both_decoded_digests in retry_observations::binds_both_decoded_digests_and_the_sequence
}

}
