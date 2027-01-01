use cma_sandbox_adapter::{hosted_native_http_lane::NativeHttpLane, hosted_transport_policy::*};
use vstd::prelude::*;

verus! {

pub fn checks_status_and_control_lanes() {
    let status = hosted_status_lane(true);
    let control = hosted_status_lane(false);
    assert(status == NativeHttpLane::Status && control == NativeHttpLane::Control); // checks hosted_status_lane_rule with hosted_transport_policy_checks::checks_status_and_control_lanes in hosted_conversation_transport::status_keeps_its_original_http_lane
}

pub fn checks_attachment_authority() {
    let qualified = retained_attachment_authorized(1, true);
    let zero = retained_attachment_authorized(0, true);
    let relative = retained_attachment_authorized(1, false);
    assert(qualified && !zero && !relative); // checks retained_attachment_authority_rule with hosted_transport_policy_checks::checks_attachment_authority in hosted_conversation_transport::attachment_and_recovery_keep_original_authority
}

pub fn checks_recovery_prompt() {
    let idle = capacity_recovery_prompt_confirmed(false, false);
    let live = capacity_recovery_prompt_confirmed(true, true);
    let missing = capacity_recovery_prompt_confirmed(true, false);
    assert(idle && live && !missing); // checks capacity_recovery_prompt_rule with hosted_transport_policy_checks::checks_recovery_prompt in hosted_conversation_transport::attachment_and_recovery_keep_original_authority
}

pub fn checks_exact_channel() {
    let exact = hosted_attached_conversation(Some("original"), "original");
    let different = hosted_attached_conversation(Some("other"), "original");
    let absent = hosted_attached_conversation(None, "original");
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    assert(exact && !different && !absent); // checks hosted_attached_conversation_rule with hosted_transport_policy_checks::checks_exact_channel in hosted_conversation_transport::attachment_and_recovery_keep_original_authority
}

pub fn checks_bound_file_read() {
    let exact = hosted_bound_file_matches(Some("handle"), "handle", true, Some("sandbox"), "sandbox", Some("digest"), "digest");
    let other_pod = hosted_bound_file_matches(Some("handle"), "handle", false, Some("sandbox"), "sandbox", Some("digest"), "digest");
    let no_handle = hosted_bound_file_matches(None, "handle", true, Some("sandbox"), "sandbox", Some("digest"), "digest");
    let no_sandbox = hosted_bound_file_matches(Some("handle"), "handle", true, None, "sandbox", Some("digest"), "digest");
    let no_digest = hosted_bound_file_matches(Some("handle"), "handle", true, Some("sandbox"), "sandbox", None, "digest");
    assert(exact && !other_pod && !no_handle && !no_sandbox && !no_digest); // checks hosted_bound_file_rule with hosted_transport_policy_checks::checks_bound_file_read in hosted_conversation_transport::file_read_requires_all_binding_fields
}

}
