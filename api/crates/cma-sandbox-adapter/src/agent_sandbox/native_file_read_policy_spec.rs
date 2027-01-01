verus! {

pub open spec fn native_file_read_eligible_rule(enabled: bool, native_home: bool, result: bool) -> bool {
    result <==> enabled && native_home
}

pub open spec fn native_file_read_cache_rule(
    observed_boot: &str, requested_boot: &str, remaining: Option<u128>, margin: u128, result: bool,
) -> bool {
    result <==> observed_boot@ == requested_boot@ && match remaining {
        Some(remaining) => remaining > margin,
        None => false,
    }
}

pub open spec fn native_file_read_receipt_rule(
    observed: (&str, u64), requested: (&str, u64), result: bool,
) -> bool {
    result <==> observed.0@ == requested.0@ && observed.1 <= requested.1
}

pub open spec fn native_file_read_legacy_rule(
    retryable: bool, code: &str, detail: &str, result: bool,
) -> bool {
    result <==> code@ == "malformed_frame"@
        && detail@ == "runtime frame does not match the shared schema"@
        && !retryable
}

}
