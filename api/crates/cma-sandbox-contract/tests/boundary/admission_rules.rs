use cma_sandbox_contract::ingress_budget::admission_rules::{
    attachment_admission, next_attachment_slot, policy_root_admitted, AttachmentAdmission,
};

#[test]
fn root_policy_checks_exact_capacity_and_both_identity_slots() {
    assert!(policy_root_admitted(false, false, 100, 100));
    assert!(!policy_root_admitted(true, false, 100, 100));
    assert!(!policy_root_admitted(false, true, 100, 100));
    assert!(!policy_root_admitted(false, false, 99, 100));
}

#[test]
fn attachment_admission_uses_the_original_first_refusal() {
    assert_eq!(attachment_admission(None, true), AttachmentAdmission::Unconfigured);
    assert_eq!(attachment_admission(Some(2), true), AttachmentAdmission::Attached);
    assert_eq!(attachment_admission(Some(7), false), AttachmentAdmission::Acquire(7));
}

#[test]
fn attachment_slot_does_not_exceed_the_exact_ceiling() {
    assert_eq!(next_attachment_slot(4, 5), Some(5));
    assert_eq!(next_attachment_slot(5, 5), None);
    assert_eq!(next_attachment_slot(usize::MAX, usize::MAX), None);
}
