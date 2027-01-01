use cma_sandbox_domain::first_message::FirstMessagePurpose;
use cma_sandbox_domain::trigger_first_message_binding::{
    first_message_onboarding_is_setup, same_first_message_onboarding, TriggerFirstMessageOnboarding,
};
use vstd::prelude::*;

verus! {

pub fn check_first_message_onboarding_equality(
    left: &TriggerFirstMessageOnboarding, right: &TriggerFirstMessageOnboarding,
) {
    let equal = same_first_message_onboarding(left, right);
    assert(equal ==> left.purpose == right.purpose); // checks first_message_onboarding_equality_rule with trigger_first_message_binding_client::check_first_message_onboarding_equality in first_message::retained_trigger_binding_keeps_its_wire_fields_and_onboarding_key
    assert(equal == (left.operation_id@ == right.operation_id@
        && left.purpose == right.purpose && left.desktop == right.desktop));
    let original = TriggerFirstMessageOnboarding {
        operation_id: "operation".to_owned(), purpose: FirstMessagePurpose::Setup, desktop: true,
    };
    let task = TriggerFirstMessageOnboarding {
        operation_id: "operation".to_owned(), purpose: FirstMessagePurpose::Task, desktop: true,
    };
    let exact = same_first_message_onboarding(&original, &original);
    let different = same_first_message_onboarding(&original, &task);
    assert(exact && !different);
}

pub fn check_first_message_onboarding_setup(onboarding: Option<FirstMessagePurpose>) {
    let setup = first_message_onboarding_is_setup(onboarding);
    assert(setup == (onboarding == Some(FirstMessagePurpose::Setup))); // checks first_message_onboarding_setup_rule with trigger_first_message_binding_client::check_first_message_onboarding_setup in first_message::retained_trigger_binding_keeps_its_wire_fields_and_onboarding_key
    let accepted = first_message_onboarding_is_setup(Some(FirstMessagePurpose::Setup));
    let task = first_message_onboarding_is_setup(Some(FirstMessagePurpose::Task));
    let missing = first_message_onboarding_is_setup(None);
    assert(accepted && !task && !missing);
}

}
