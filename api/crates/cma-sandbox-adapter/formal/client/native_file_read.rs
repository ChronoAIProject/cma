use cma_sandbox_adapter::native_file_read_policy::*;
use vstd::prelude::*;

verus! {

pub fn file_read_requires_both_admission_inputs() {
    let enabled = native_file_read_eligible(true, true);
    let off = native_file_read_eligible(false, true);
    let legacy = native_file_read_eligible(true, false);
    assert(enabled && !off && !legacy); // checks native_file_read_eligible_rule with native_file_read::file_read_requires_both_admission_inputs in native_file_read::file_read_checks_exact_authority_and_reply
}

pub fn cached_file_read_needs_the_same_boot_and_strict_margin() {
    proof { reveal_strlit("boot"); reveal_strlit("replacement"); }
    let live = native_file_read_cache_matches("boot", "boot", Some(21), 20);
    let wrong_boot = native_file_read_cache_matches("boot", "replacement", Some(21), 20);
    let at_margin = native_file_read_cache_matches("boot", "boot", Some(20), 20);
    let expired = native_file_read_cache_matches("boot", "boot", None, 20);
    assert(live && !wrong_boot && !at_margin && !expired); // checks native_file_read_cache_rule with native_file_read::cached_file_read_needs_the_same_boot_and_strict_margin in native_file_read::file_read_checks_exact_authority_and_reply
}

pub fn file_read_receipt_keeps_both_path_and_byte_limit() {
    proof { reveal_strlit("file"); reveal_strlit("other"); }
    let allowed = native_file_read_receipt_matches(("file", 3), ("file", 3));
    let too_large = native_file_read_receipt_matches(("file", 4), ("file", 3));
    let wrong_path = native_file_read_receipt_matches(("other", 0), ("file", 3));
    assert(allowed && !too_large && !wrong_path); // checks native_file_read_receipt_rule with native_file_read::file_read_receipt_keeps_both_path_and_byte_limit in native_file_read::file_read_checks_exact_authority_and_reply
}

pub fn legacy_fallback_needs_the_exact_nonretryable_schema_refusal() {
    proof {
        reveal_strlit("malformed_frame");
        reveal_strlit("runtime frame does not match the shared schema");
        reveal_strlit("other");
    }
    let schema = "runtime frame does not match the shared schema";
    let legacy = native_file_read_legacy_refusal(false, "malformed_frame", schema);
    let retryable = native_file_read_legacy_refusal(true, "malformed_frame", schema);
    let wrong_code = native_file_read_legacy_refusal(false, "other", schema);
    let wrong_detail = native_file_read_legacy_refusal(false, "malformed_frame", "other");
    assert(legacy && !retryable && !wrong_code && !wrong_detail); // checks native_file_read_legacy_rule with native_file_read::legacy_fallback_needs_the_exact_nonretryable_schema_refusal in native_file_read::file_read_checks_exact_authority_and_reply
}

}
