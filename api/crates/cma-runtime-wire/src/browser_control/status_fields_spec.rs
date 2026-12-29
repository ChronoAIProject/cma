use super::{browser_input_valid_rule, command_fields::{browser_control_identifier_rule, command_fields_rule}};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
pub open spec fn control_request_rule(request: &BrowserControlRequest) -> bool {
    &&& browser_control_identifier_rule(encode_utf8(request.actor@), 128)
    &&& browser_control_identifier_rule(encode_utf8(request.client_id@), 64)
    &&& command_fields_rule(request.command, request.context_id.is_some(), request.operation_id.is_some(),
        request.expected_revision.is_some(), request.lease_token.is_some(), request.input.is_some())
    &&& match request.input { Some(ref input) => browser_input_valid_rule(input), None => true }
}

pub open spec fn optional_control_text_rule(value: Option<&str>, maximum: usize) -> bool {
    value.is_none() || value.unwrap().spec_bytes().len() <= maximum
}

pub open spec fn control_audit_rule(event: &BrowserControlAudit, revision: u64) -> bool {
    &&& event.revision <= revision
    &&& (event.kind@ == "acquired"@ || event.kind@ == "input"@ || event.kind@ == "returned"@
        || event.kind@ == "renewed"@ || event.kind@ == "expired"@ || event.kind@ == "unknown"@)
    &&& encode_utf8(event.actor@).len() <= 128
    &&& encode_utf8(event.client_id@).len() <= 64
    &&& encode_utf8(event.at@).len() <= 32
}

pub open spec fn control_status_rule(status: &BrowserControlStatus) -> bool {
    &&& status.lease_duration_ms == 15000
    &&& status.audit@.len() <= 128
    &&& (status.client_id.is_none() || encode_utf8(status.client_id.unwrap()@).len() <= 64)
    &&& (status.expires_at.is_none() || encode_utf8(status.expires_at.unwrap()@).len() <= 32)
    &&& (status.state is User ==> status.client_id.is_some() && status.expires_at.is_some())
    &&& forall |i: int| 0 <= i < status.audit@.len() ==> control_audit_rule(#[trigger] &status.audit@[i], status.revision)
    &&& forall |i: int| 1 <= i < status.audit@.len() ==> (#[trigger] status.audit@[i]).revision > status.audit@[i - 1].revision
}
}
