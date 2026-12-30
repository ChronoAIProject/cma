verus! {

pub open spec fn numbered_cleanup_rule(state: CleanupIntent, kind: CleanupIntent, executing: bool, result: bool) -> bool {
    result == (executing && state == kind && state != CleanupIntent::Other)
}

pub open spec fn cleanup_retry_claim_rule(original: (u64, u64), current: (u64, u64), holder: &str, claimant: &str, lease_fence: u64, operation_fence: u64, unexpired: bool, result: bool) -> bool {
    let unchanged_lease = (holder@, lease_fence) == (claimant@, operation_fence);
    let progressed = original.0 <= current.0 && original.1 <= current.1;
    result == (progressed && unchanged_lease && 0 < operation_fence && unexpired)
}

pub open spec fn cleanup_lease_expiry_rule(lease_until_ms: i64, result: Option<u64>) -> bool {
    match result {
        Some(value) => value as int == lease_until_ms as int,
        None => lease_until_ms < 0,
    }
}

}
