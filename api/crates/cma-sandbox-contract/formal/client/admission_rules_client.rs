use cma_sandbox_contract::ingress_budget::admission_rules::{
    attachment_admission, next_attachment_slot, policy_root_admitted, AttachmentAdmission,
};
use vstd::prelude::*;

verus! {

pub fn check_ingress_policy_root() {
    let admitted = policy_root_admitted(false, false, 100, 100);
    assert(admitted); // checks ingress_policy_root_rule with admission_rules_client::check_ingress_policy_root in admission_rules::root_policy_checks_exact_capacity_and_both_identity_slots
    let child = policy_root_admitted(true, false, 100, 100);
    assert(!child);
    let attached = policy_root_admitted(false, true, 100, 100);
    assert(!attached);
    let smaller = policy_root_admitted(false, false, 99, 100);
    assert(!smaller);
}

pub fn check_attachment_admission() {
    let missing = attachment_admission(None, true);
    assert(missing == AttachmentAdmission::Unconfigured); // checks attachment_admission_rule with admission_rules_client::check_attachment_admission in admission_rules::attachment_admission_uses_the_original_first_refusal
    let attached = attachment_admission(Some(2), true);
    assert(attached == AttachmentAdmission::Attached);
    let accepted = attachment_admission(Some(7), false);
    assert(accepted == AttachmentAdmission::Acquire(7));
}

pub fn check_attachment_slot() {
    let next = next_attachment_slot(4, 5);
    assert(next == Some(5)); // checks attachment_slot_rule with admission_rules_client::check_attachment_slot in admission_rules::attachment_slot_does_not_exceed_the_exact_ceiling
    let full = next_attachment_slot(5, 5);
    assert(full is None);
    let overflow = next_attachment_slot(usize::MAX, usize::MAX);
    assert(overflow is None);
}

}
