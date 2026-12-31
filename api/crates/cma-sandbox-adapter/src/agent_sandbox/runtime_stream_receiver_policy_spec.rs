verus! {

pub open spec fn receiver_transition_generation_rule(
    transition: ReceiverTransition, captured: Option<u64>, requested: u64, result: bool,
) -> bool {
    result <==> captured.is_some() && captured.unwrap() > 0
        && match transition {
            ReceiverTransition::Replacement => captured.unwrap() < requested,
            ReceiverTransition::Pause => captured.unwrap() <= requested,
            ReceiverTransition::Retirement => captured.unwrap() == requested,
        }
}

pub open spec fn receiver_captured_identity_rule(
    name: &str, uid: &str, captured_name: &str, captured_uid: &str, captured_pod_uid: &str,
    result: bool,
) -> bool {
    result <==> name@ == captured_name@ && uid@ == captured_uid@ && captured_pod_uid@.len() != 0
}

pub open spec fn receiver_member_observation_rule(
    transition: ReceiverTransition, actual_name: &str, expected_name: &str, deleting: bool,
    ready: bool, operating_mode: Option<&str>, sandbox: Option<&str>, expected_sandbox: &str,
    generation: Option<&str>, expected_generation: &str, result: bool,
) -> bool {
    result <==> actual_name@ == expected_name@ && sandbox.is_some() && sandbox.unwrap()@ == expected_sandbox@
        && match transition {
            ReceiverTransition::Replacement => !deleting && ready
                && operating_mode.is_some() && operating_mode.unwrap()@ == "Running"@
                && generation.is_some() && generation.unwrap()@ == expected_generation@,
            ReceiverTransition::Pause => !deleting
                && operating_mode.is_some() && operating_mode.unwrap()@ == "Suspended"@
                && generation.is_some() && generation.unwrap()@ == expected_generation@,
            ReceiverTransition::Retirement => deleting,
        }
}

pub open spec fn receiver_needs_second_absence_rule(member_name: &str, captured_name: &str, result: bool) -> bool {
    result <==> member_name@ != captured_name@
}

}
