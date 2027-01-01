verus! {

pub open spec fn hosted_status_lane_rule(status_request: bool, lane: NativeHttpLane) -> bool {
    lane == if status_request { NativeHttpLane::Status } else { NativeHttpLane::Control }
}

pub open spec fn retained_attachment_authority_rule(fence: u64, absolute: bool, allowed: bool) -> bool {
    !allowed <==> fence == 0 || !absolute
}

pub open spec fn capacity_recovery_prompt_rule(has_turn: bool, has_prompt: bool, allowed: bool) -> bool {
    !allowed <==> has_turn && !has_prompt
}

pub open spec fn hosted_attached_conversation_rule(observed: Option<&str>, expected: &str, matches: bool) -> bool {
    matches <==> observed is Some && observed->Some_0@ == expected@
}

pub open spec fn hosted_bound_file_rule(
    bound_runtime: Option<&str>, runtime: &str, same_pod: bool,
    bound_sandbox: Option<&str>, sandbox: &str,
    bound_digest: Option<&str>, digest: &str, matches: bool,
) -> bool {
    matches <==> bound_runtime is Some && bound_runtime->Some_0@ == runtime@ && same_pod
        && bound_sandbox is Some && bound_sandbox->Some_0@ == sandbox@
        && bound_digest is Some && bound_digest->Some_0@ == digest@
}

}
