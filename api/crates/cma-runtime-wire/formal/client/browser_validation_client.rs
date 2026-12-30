use cma_runtime_wire::browser::{self as observation_wire, AddressCheck, BrowserFrame, BrowserObservation};
use cma_runtime_wire::browser_control::{self as control_wire, BrowserControlAudit, BrowserControlRequest, BrowserControlStatus};

verus! {

pub fn check_browser_idle() {
    use cma_runtime_wire::browser::{BrowserObservation, BrowserState};
    let idle = BrowserObservation::idle(BrowserState::Paused);
    assert(idle.state == BrowserState::Paused && idle.max_observers == 16); // checks browser_idle_rule with check_browser_idle in browser_command::browser_idle_keeps_literal_defaults
}

pub fn check_observation_address(value: &str) {
    let actual = observation_wire::address_check(value);
    assert(actual == if value@ == "about:blank"@ { AddressCheck::Blank } else if value.spec_bytes().len() < 8193 { AddressCheck::Parse } else { AddressCheck::Refuse }); // checks observation_address_rule with check_observation_address in browser_command::observations_pin_display_and_jpeg_limits
}

pub fn check_observation_origin(scheme: &str, origin: &str, input: &str) {
    let actual = observation_wire::origin_matches(scheme, origin, input);
    assert(actual == (!(scheme@ != "http"@ && scheme@ != "https"@) && input@ == origin@)); // checks browser_origin_rule with check_observation_origin in browser_command::observations_pin_display_and_jpeg_limits
}

pub fn check_observation_fields(value: &BrowserObservation) {
    let actual = observation_wire::observation_fields_valid(value);
    let ghost invalid = value.observers > 16 || value.min_interval_ms != 1000
        || value.fresh_for_ms != 3000 || value.max_frame_bytes != 262144 || value.max_observers != 16
        || value.location@ != "Blank page"@ && value.location@ != "Local page"@ && value.location@ != "Web page"@
        || value.state is Live && (value.frame.is_none() || value.context_id.is_none());
    assert(actual == !invalid); // checks observation_fields_rule with check_observation_fields in browser_command::observations_pin_display_and_jpeg_limits
}

pub fn check_frame_fields(frame: &BrowserFrame) {
    use vstd::utf8::encode_utf8;
    let actual = observation_wire::frame_metadata_valid(frame);
    let ghost invalid = frame.sequence == 0 || frame.width != 1280 || frame.height != 720
        || frame.media_type@ != "image/jpeg"@ || encode_utf8(frame.captured_at@).len() > 32
        || encode_utf8(frame.data@).len() > 349528;
    assert(actual == !invalid); // checks observation_frame_rule with check_frame_fields in browser_command::observations_pin_display_and_jpeg_limits
}

pub fn check_jpeg_prefix(bytes: &[u8]) {
    let actual = observation_wire::jpeg_frame_bytes_valid(bytes);
    assert(actual == (3 <= bytes@.len() <= 262144 && bytes@[0] == 255 && bytes@[1] == 216 && bytes@[2] == 255)); // checks observation_jpeg_rule with check_jpeg_prefix in browser_command::observations_pin_display_and_jpeg_limits
}

pub fn check_control_request(request: &BrowserControlRequest) {
    let actual = control_wire::request_fields_valid(request);
    let actor = control_wire::browser_control_identifier(&request.actor, 128);
    let client = control_wire::browser_control_identifier(&request.client_id, 64);
    let fields = control_wire::command_fields_allowed(request.command, request.context_id.is_some(),
        request.operation_id.is_some(), request.expected_revision.is_some(), request.lease_token.is_some(), request.input.is_some());
    let input = match &request.input { Some(input) => input.valid(), None => true };
    assert(actual == (actor && client && fields && input)); // checks control_request_rule with check_control_request in browser_command::command_fields_enforce_all_presence_combinations
}

pub fn check_control_text(text: Option<&str>, max: usize) {
    let actual = control_wire::optional_control_text(text, max);
    assert(actual == !(text.is_some() && text.unwrap().spec_bytes().len() > max)); // checks optional_control_text_rule with check_control_text in browser_command::audit_retains_strict_order_and_lease_bounds
}

spec fn invalid_audit(event: &BrowserControlAudit, revision: u64) -> bool {
    use vstd::utf8::encode_utf8;
    event.revision > revision || encode_utf8(event.actor@).len() > 128
        || encode_utf8(event.client_id@).len() > 64 || encode_utf8(event.at@).len() > 32
        || (event.kind@ != "acquired"@ && event.kind@ != "input"@ && event.kind@ != "returned"@
            && event.kind@ != "renewed"@ && event.kind@ != "expired"@ && event.kind@ != "unknown"@)
}

pub fn check_audit_event(event: &BrowserControlAudit, revision: u64) {
    let actual = control_wire::audit_event_valid(event, revision);
    assert(actual == !invalid_audit(event, revision)); // checks control_audit_rule with check_audit_event in browser_command::audit_retains_strict_order_and_lease_bounds
}

pub fn check_status_fields(status: &BrowserControlStatus) {
    use vstd::utf8::encode_utf8;
    let actual = control_wire::status_fields_valid(status);
    let ghost invalid = status.lease_duration_ms != 15000 || status.audit@.len() > 128
        || status.client_id.is_some() && encode_utf8(status.client_id.unwrap()@).len() > 64
        || status.expires_at.is_some() && encode_utf8(status.expires_at.unwrap()@).len() > 32
        || status.state is User && (status.client_id.is_none() || status.expires_at.is_none())
        || exists |i: int| 0 <= i < status.audit@.len() && invalid_audit(#[trigger] &status.audit@[i], status.revision)
        || exists |i: int| 1 <= i < status.audit@.len() && (#[trigger] status.audit@[i]).revision <= status.audit@[i - 1].revision;
    assert(actual == !invalid); // checks control_status_rule with check_status_fields in browser_command::audit_retains_strict_order_and_lease_bounds
}

}
