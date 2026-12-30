verus! {

pub open spec fn message_kind_rule(id: Option<RpcId>, method: Option<&str>, kind: MessageKind) -> bool {
    match kind {
        MessageKind::Request(request_id, name) => id == Some(request_id) && method == Some(name),
        MessageKind::Notification(name) => id.is_none() && method == Some(name),
        MessageKind::Response(response_id) => id == Some(response_id) && method.is_none(),
        MessageKind::MissingIdAndMethod => id.is_none() && method.is_none(),
    }
}

}
