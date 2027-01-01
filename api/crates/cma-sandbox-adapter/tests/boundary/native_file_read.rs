use cma_sandbox_adapter::native_file_read_policy::*;

#[test]
fn file_read_checks_exact_authority_and_reply() {
    assert!(native_file_read_eligible(true, true));
    assert!(!native_file_read_eligible(false, true));
    assert!(!native_file_read_eligible(true, false));
    assert!(native_file_read_cache_matches("boot", "boot", Some(21), 20));
    assert!(!native_file_read_cache_matches("boot", "new", Some(21), 20));
    assert!(!native_file_read_cache_matches("boot", "boot", Some(20), 20));
    assert!(!native_file_read_cache_matches("boot", "boot", None, 20));
    assert!(native_file_read_receipt_matches(("file", 3), ("file", 3)));
    assert!(!native_file_read_receipt_matches(("file", 4), ("file", 3)));
    assert!(!native_file_read_receipt_matches(("other", 0), ("file", 3)));
    let schema = "runtime frame does not match the shared schema";
    assert!(native_file_read_legacy_refusal(false, "malformed_frame", schema));
    assert!(!native_file_read_legacy_refusal(true, "malformed_frame", schema));
    assert!(!native_file_read_legacy_refusal(false, "other", schema));
    assert!(!native_file_read_legacy_refusal(false, "malformed_frame", "other"));
}
