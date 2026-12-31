verus! {

pub open spec fn first_message_onboarding_equality_rule(
    left: &TriggerFirstMessageOnboarding, right: &TriggerFirstMessageOnboarding, equal: bool,
) -> bool {
    equal == ((left.operation_id@, left.purpose, left.desktop)
        == (right.operation_id@, right.purpose, right.desktop))
}

pub open spec fn first_message_onboarding_setup_rule(
    onboarding: Option<FirstMessagePurpose>, setup: bool,
) -> bool {
    setup == (onboarding == Some(FirstMessagePurpose::Setup))
}

}
