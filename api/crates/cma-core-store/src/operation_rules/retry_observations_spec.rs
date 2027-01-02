verus! {

pub open spec fn control_retry_observed_hash_result<E>(
    digest: Result<&[u8], E>, expected_digest: &[u8], raw_head: Result<&[u8], E>,
    expected_head: &[u8], head: u64, sequence: u64, matches: bool,
) -> bool {
    let same_digest = digest matches Ok(bytes) && bytes@ == expected_digest@;
    let same_head = raw_head matches Ok(bytes) && bytes@ == expected_head@;
    &&& (matches ==> same_digest && same_head && head == sequence)
    &&& (same_digest && same_head && head == sequence ==> matches)
}

}
