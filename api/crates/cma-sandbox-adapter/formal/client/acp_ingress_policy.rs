use cma_sandbox_adapter::hosted_acp_ingress_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn update(admitted: bool, method: Option<&str>, observed: bool) {
    let route = ingress_update_route(admitted,method,observed);
    let permission = ingress_update_route(true,Some("session/request_permission"),true);
    let session = ingress_update_route(true,Some("session/update"),false);
    let duplicate = ingress_update_route(true,Some("session/update"),true);
    let legacy = ingress_update_route(false,Some("session/request_permission"),false);
    assert(route == (if !admitted || method is None { UpdateRoute::Skip } else if method->Some_0@ == "session/request_permission"@ { UpdateRoute::Permission } else if !observed && method->Some_0@ == "session/update"@ { UpdateRoute::Session } else { UpdateRoute::Skip }) && permission == UpdateRoute::Permission && session == UpdateRoute::Session && duplicate == UpdateRoute::Skip && legacy == UpdateRoute::Skip); // checks ingress_update_route_rule with acp_ingress_policy::update in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn terminal(admitted: bool, method: bool, id: bool) {
    let actual = ingress_terminal_allowed(admitted,method,id);
    let response = ingress_terminal_allowed(true,false,true);
    let request = ingress_terminal_allowed(true,true,true);
    let missing = ingress_terminal_allowed(true,false,false);
    assert(actual == (admitted && !method && id) && response && !request && !missing); // checks ingress_terminal_rule with acp_ingress_policy::terminal in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn control(control: bool, bytes: usize) {
    let actual = ingress_control_size_allowed(control,bytes);
    let bound = ingress_control_size_allowed(true,4096);
    let excess = ingress_control_size_allowed(true,4097);
    let data = ingress_control_size_allowed(false,4097);
    assert(actual == (!control || bytes <= 4096) && bound && !excess && data); // checks ingress_control_size_rule with acp_ingress_policy::control in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn wire(previous: usize, bytes: usize, maximum: usize) {
    let actual = ingress_wire_size(previous,bytes,maximum);
    let bound = ingress_wire_size(50,50,100);
    let excess = ingress_wire_size(50,51,100);
    let overflow = ingress_wire_size(usize::MAX,1,usize::MAX);
    assert((match actual { Some(total) => total as int == previous as int + bytes as int && total <= maximum, None => previous as int + bytes as int > maximum as int }) && bound == Some(100) && excess is None && overflow is None); // checks ingress_wire_size_rule with acp_ingress_policy::wire in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn diagnostic(bytes: usize) {
    let actual = terminal_diagnostic_size(bytes);
    let regular = terminal_diagnostic_size(12);
    let overflow = terminal_diagnostic_size(usize::MAX);
    assert((match actual { Some(total) => total as int == 3 * bytes as int + 1024, None => 3 * bytes as int + 1024 > usize::MAX as int }) && regular == Some(1060) && overflow is None); // checks terminal_diagnostic_size_rule with acp_ingress_policy::diagnostic in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn attachment(count: usize) {
    let actual = positive_attachment_count(count);
    let positive = positive_attachment_count(1);
    let zero = positive_attachment_count(0);
    assert(actual == (count > 0) && positive && !zero); // checks positive_attachment_count_rule with acp_ingress_policy::attachment in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn prompt(value: &str) {
    let actual = ingress_prompt_id(value);
    let ghost bytes = value.spec_bytes();
    let ghost prefix = "cma-prompt-v1-".spec_bytes();
    assert(actual == (bytes.len() == prefix.len() + 64 && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i]) && (forall |i: int| prefix.len() <= i < bytes.len() ==> { let b = #[trigger] bytes[i]; (b'0' <= b <= b'9') || (b'a' <= b <= b'f') || (b'A' <= b <= b'F') }))); // checks ingress_prompt_id_rule with acp_ingress_policy::prompt in acp_ingress_policy::original_admitted_ingress_boundaries
}

pub fn control_write(retired: Option<bool>) {
    let selected = control_write_route(retired);
    let legacy = control_write_route(None);
    let ended = control_write_route(Some(true));
    let active = control_write_route(Some(false));
    let ghost expected = match retired {
        None => ControlWriteRoute::Legacy,
        Some(true) => ControlWriteRoute::Retired,
        Some(false) => ControlWriteRoute::Admitted,
    };
    assert(selected == expected && legacy == ControlWriteRoute::Legacy && ended == ControlWriteRoute::Retired && active == ControlWriteRoute::Admitted); // checks control_write_route_rule with acp_ingress_policy::control_write in hosted::live::acp::ingress::tests::control_replies_keep_the_original_retired_route_and_error_ownership
}

pub fn control_outcome<E>(admitted: bool, sent: Result<(), E>) {
    let ghost expected = if admitted { sent } else { Ok(()) };
    let selected = control_reply_result(admitted, sent);
    let legacy = control_reply_result(false, Err(7u8));
    let owned = control_reply_result(true, Err(7u8));
    let success = control_reply_result(true, Ok::<(), u8>(()));
    assert(selected == expected && legacy == Ok(()) && owned == Err(7u8) && success == Ok(())); // checks control_reply_result_rule with acp_ingress_policy::control_outcome in hosted::live::acp::ingress::tests::control_replies_keep_the_original_retired_route_and_error_ownership
}

}
