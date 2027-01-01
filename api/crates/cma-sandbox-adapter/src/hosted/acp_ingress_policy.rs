//! Bound the admitted ACP ingress and preserve the original update route.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_ingress_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateRoute {
    Skip,
    Permission,
    Session,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures ingress_update_route_rule(admitted, method, observed, route)))]
pub fn ingress_update_route(admitted: bool, method: Option<&str>, observed: bool) -> UpdateRoute {
    if !admitted {
        return UpdateRoute::Skip;
    }
    let Some(method) = method else { return UpdateRoute::Skip; };
    if method == "session/request_permission" {
        UpdateRoute::Permission
    } else if !observed && method == "session/update" {
        UpdateRoute::Session
    } else {
        UpdateRoute::Skip
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ingress_terminal_rule(admitted, method_present, id_present, allowed)))]
pub fn ingress_terminal_allowed(admitted: bool, method_present: bool, id_present: bool) -> bool {
    admitted && !method_present && id_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ingress_control_size_rule(control, bytes, allowed)))]
pub fn ingress_control_size_allowed(control: bool, bytes: usize) -> bool {
    !control || bytes <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_wire_size_rule(previous, bytes, maximum, result)))]
pub fn ingress_wire_size(previous: usize, bytes: usize, maximum: usize) -> Option<usize> {
    let total = previous.checked_add(bytes)?;
    if total <= maximum { Some(total) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_diagnostic_size_rule(bytes, result)))]
pub fn terminal_diagnostic_size(bytes: usize) -> Option<usize> {
    bytes.checked_mul(3)?.checked_add(1024)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures positive_attachment_count_rule(count, allowed)))]
pub fn positive_attachment_count(count: usize) -> bool {
    count != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ingress_prompt_id_rule(value.spec_bytes(), allowed)))]
pub fn ingress_prompt_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    let prefix = "cma-prompt-v1-".as_bytes();
    if bytes.len() < prefix.len() || bytes.len() - prefix.len() != 64 {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), prefix@ == "cma-prompt-v1-".spec_bytes(),
            bytes.len() == prefix.len() + 64,
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
    ))]
    for index in 0..prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), prefix@ == "cma-prompt-v1-".spec_bytes(),
            bytes.len() == prefix.len() + 64,
            forall |i: int| 0 <= i < index ==> {
                let byte = #[trigger] bytes@[i];
                if i < prefix@.len() { byte == prefix@[i] } else { ingress_prompt_ascii_hex(byte) }
            },
    ))]
    for index in prefix.len()..bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || (b'A'..=b'F').contains(&byte)) {
            return false;
        }
    }
    true
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlWriteRoute {
    Legacy,
    Retired,
    Admitted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures control_write_route_rule(retired, route)))]
pub fn control_write_route(retired: Option<bool>) -> ControlWriteRoute {
    match retired {
        None => ControlWriteRoute::Legacy,
        Some(true) => ControlWriteRoute::Retired,
        Some(false) => ControlWriteRoute::Admitted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_reply_result_rule(admitted, sent, result)))]
pub fn control_reply_result<E>(admitted: bool, sent: Result<(), E>) -> Result<(), E> {
    if admitted { sent } else { Ok(()) }
}
