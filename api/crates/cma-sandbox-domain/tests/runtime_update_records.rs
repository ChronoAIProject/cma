use cma_sandbox_domain::runtime_update_records::valid_version;

#[test]
fn retained_versions_preserve_the_legacy_text_bound() {
    assert!(valid_version(" v "));
    assert!(valid_version(&"é".repeat(256)));
    assert!(!valid_version(&"é".repeat(257)));
    for invalid in ["", "\u{2003}", "v\n1", "v\u{0085}1"] {
        assert!(!valid_version(invalid));
    }
}
