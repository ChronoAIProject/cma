use cma_sandbox_adapter::deployment_metadata_policy::*;

#[test]
fn metadata_keeps_original_positive_generation_and_labels() {
    assert!(metadata_text_valid("é", 2));
    assert!(!metadata_text_valid("é", 1));
    assert!(!metadata_text_valid(" leading", 64));
    assert!(!metadata_text_valid("trailing ", 64));
    assert!(!metadata_text_valid("control\0", 64));
    assert_eq!(metadata_generation(b"1"), Some(1));
    assert_eq!(metadata_generation(b"18446744073709551615"), Some(u64::MAX));
    for value in [b"".as_slice(), b"0", b"01", b"+1", b"1 ", b"18446744073709551616"] {
        assert_eq!(metadata_generation(value), None);
    }
}
