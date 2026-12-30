use crate::RpcId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("message_kind_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MessageKind<'a> {
    Request(RpcId, &'a str),
    Notification(&'a str),
    Response(RpcId),
    MissingIdAndMethod,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_kind_rule(id, method, result)))]
pub fn classify_message(id: Option<RpcId>, method: Option<&str>) -> MessageKind<'_> {
    match (id, method) {
        (Some(id), Some(method)) => MessageKind::Request(id, method),
        (None, Some(method)) => MessageKind::Notification(method),
        (Some(id), None) => MessageKind::Response(id),
        (None, None) => MessageKind::MissingIdAndMethod,
    }
}
