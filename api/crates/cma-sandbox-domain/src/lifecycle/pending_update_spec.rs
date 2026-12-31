use crate::profiles::rules::runtime_image_rule;

verus! {

pub closed spec fn pending_update_target(pin: &PendingFollowupUpdate) -> Seq<char> {
    pin.0@
}

pub open spec fn pending_update_borrow(pin: &PendingFollowupUpdate, result: &str) -> bool {
    result@ == pending_update_target(pin)
}

pub open spec fn pending_update_result(
    target: String, result: Result<PendingFollowupUpdate, super::SandboxModelError>,
) -> bool {
    match result {
        Ok(pin) => runtime_image_rule(vstd::utf8::encode_utf8(target@), true) && pending_update_target(&pin) == target@,
        Err(super::SandboxModelError::InvalidValue { field }) =>
            runtime_image_rule(vstd::utf8::encode_utf8(target@), false)
                && field@ == "sandbox.pending_followup_update"@,
        Err(_) => false,
    }
}

}
