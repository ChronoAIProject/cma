use cma_sandbox_adapter::hosted_open_notice::open_notice_identity_matches;

#[test]
fn open_notice_identity_requires_exact_original_text() {
    for (expected, wrong) in [
        ("agent-1", "agent-2"),
        ("sandbox-original", "Sandbox-original"),
        ("operation-original", "operation-original "),
    ] {
        assert!(open_notice_identity_matches(expected, expected));
        assert!(!open_notice_identity_matches(expected, wrong));
    }
}
