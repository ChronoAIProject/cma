//! Admission and reply checks for a file read on a verified native Runtime.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_file_read_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_file_read_eligible_rule(enabled, native_home, result)))]
pub fn native_file_read_eligible(enabled: bool, native_home: bool) -> bool {
    enabled && native_home
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_file_read_cache_rule(observed_boot, requested_boot, remaining, margin, result)))]
pub fn native_file_read_cache_matches(
    observed_boot: &str,
    requested_boot: &str,
    remaining: Option<u128>,
    margin: u128,
) -> bool {
    observed_boot == requested_boot
        && super::relay_readiness_retry_policy::relay_retry_before_deadline(margin, remaining)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_file_read_receipt_rule(observed, requested, result)))]
pub fn native_file_read_receipt_matches(observed: (&str, u64), requested: (&str, u64)) -> bool {
    observed.0 == requested.0 && observed.1 <= requested.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_file_read_legacy_rule(retryable, code, detail, result)))]
pub fn native_file_read_legacy_refusal(retryable: bool, code: &str, detail: &str) -> bool {
    !retryable && code == "malformed_frame" && detail == "runtime frame does not match the shared schema"
}
