use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn ingress_update_route_rule(admitted: bool, method: Option<&str>, observed: bool, route: UpdateRoute) -> bool {
    route == if !admitted || method is None { UpdateRoute::Skip }
        else if method->Some_0@ == "session/request_permission"@ { UpdateRoute::Permission }
        else if !observed && method->Some_0@ == "session/update"@ { UpdateRoute::Session }
        else { UpdateRoute::Skip }
}

pub open spec fn ingress_terminal_rule(admitted: bool, method_present: bool, id_present: bool, allowed: bool) -> bool {
    allowed <==> admitted && !method_present && id_present
}

pub open spec fn ingress_control_size_rule(control: bool, bytes: usize, allowed: bool) -> bool {
    allowed <==> !control || bytes <= 4096
}

pub open spec fn ingress_wire_size_rule(previous: usize, bytes: usize, maximum: usize, result: Option<usize>) -> bool {
    match result {
        Some(total) => total as int == previous as int + bytes as int && total <= maximum,
        None => previous as int + bytes as int > maximum as int,
    }
}

pub open spec fn terminal_diagnostic_size_rule(bytes: usize, result: Option<usize>) -> bool {
    match result {
        Some(total) => total as int == 3 * bytes as int + 1024,
        None => 3 * bytes as int + 1024 > usize::MAX as int,
    }
}

pub open spec fn positive_attachment_count_rule(count: usize, allowed: bool) -> bool {
    allowed <==> count > 0
}

pub open spec fn ingress_prompt_ascii_hex(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || (b'a' <= byte <= b'f') || (b'A' <= byte <= b'F')
}

pub open spec fn ingress_prompt_id_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    let prefix = "cma-prompt-v1-".spec_bytes();
    allowed <==> bytes.len() == prefix.len() + 64
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i])
        && (forall |i: int| prefix.len() <= i < bytes.len() ==> ingress_prompt_ascii_hex(#[trigger] bytes[i]))
}


pub open spec fn control_write_route_rule(retired: Option<bool>, route: ControlWriteRoute) -> bool {
    route == (match retired {
        None => ControlWriteRoute::Legacy,
        Some(true) => ControlWriteRoute::Retired,
        Some(false) => ControlWriteRoute::Admitted,
    })
}

pub open spec fn control_reply_result_rule<E>(admitted: bool, sent: Result<(), E>, result: Result<(), E>) -> bool {
    result == (if admitted { sent } else { Ok(()) })
}

}
