use cma_sandbox_domain::home_restore_custody::{
    restore_replacement_allowed, revive_restore_pin, SandboxHomeRestoreEvidenceKind,
    SandboxHomeRestoreEvidenceKind::*,
};
use serde_json::{from_value, json, to_value};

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
        assert_eq!(
            from_value::<SandboxHomeRestoreEvidenceKind>(json!(tag)).unwrap(),
            kind
        );
    }
    assert!(from_value::<SandboxHomeRestoreEvidenceKind>(json!("other")).is_err());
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

#[test]
fn pending_or_same_operation_restore_pins_revive() {
    assert!(!revive_restore_pin(None, "revive-2"));
    assert!(revive_restore_pin(Some(("revive-1", false)), "revive-2"));
    assert!(revive_restore_pin(Some(("revive-2", false)), "revive-2"));
    assert!(revive_restore_pin(Some(("revive-2", true)), "revive-2"));
    assert!(!revive_restore_pin(Some(("revive-1", true)), "revive-2"));
}
