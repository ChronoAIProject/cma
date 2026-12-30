use cma_sandbox_domain::home_restore_custody::{
    restore_replacement_allowed, SandboxHomeRestoreEvidenceKind::*,
};
use serde_json::{json, to_value};

#[test]
fn replacement_requires_the_original_present_or_unbound_generation() {
    for (kind, tag) in [
        (Gone, "gone"),
        (Deleting, "deleting"),
        (Unbound, "unbound"),
        (Present, "present"),
        (Unreadable, "unreadable"),
    ] {
        assert_eq!(to_value(kind).unwrap(), json!(tag));
    }
    for kind in [Present, Unbound] {
        assert!(restore_replacement_allowed(kind, Some("01"), Some("01")));
        assert!(!restore_replacement_allowed(kind, Some("01"), Some("1")));
        assert!(!restore_replacement_allowed(kind, None, Some("01")));
        assert!(!restore_replacement_allowed(kind, Some("01"), None));
    }
    for kind in [Gone, Deleting, Unreadable] {
        assert!(restore_replacement_allowed(kind, None, None));
    }
}
