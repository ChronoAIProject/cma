verus! {

pub open spec fn receipt_lease_rule(expected_token: Option<&str>, current_fence: Option<u64>, proposed: Option<ReceiptLeaseIdentity<'_>>, result: bool) -> bool {
    result <==> proposed.is_none()
        || (proposed.is_some() && expected_token.is_some()
            && expected_token->Some_0@ == proposed->Some_0.token@
            && current_fence == Some(proposed->Some_0.fence))
}

pub open spec fn receipt_event_at(id: &str, previous: u64, index: int, event: ReceiptAuditIdentity<'_>) -> bool {
    event.deletion_id@ == id@ && event.sequence as int == previous as int + index + 1
}

pub open spec fn receipt_audit_sequence_rule(id: &str, previous: u64, next: u64, events: Seq<ReceiptAuditIdentity<'_>>, result: bool) -> bool {
    result <==> next as int == previous as int + events.len()
        && (forall|i: int| 0 <= i < events.len() ==> receipt_event_at(id, previous, i, #[trigger] events[i]))
}

pub open spec fn receipt_reuse_rule<T>(replayed: Option<T>, active: Option<T>, result: Option<T>) -> bool {
    &&& (replayed.is_some() ==> result == replayed)
    &&& (replayed.is_none() ==> result == active)
}

pub open spec fn receipt_header_rule<I>(schema: Option<i64>, expected: i64, id: Option<I>, result: ReceiptHeader<I>) -> bool {
    match result {
        ReceiptHeader::UnsupportedSchema => schema != Some(expected),
        ReceiptHeader::MissingIdentity => schema == Some(expected) && id.is_none(),
        ReceiptHeader::Decode(identity) => schema == Some(expected) && id == Some(identity),
    }
}

pub open spec fn replay_key_projection_rule(observed: Seq<Option<&str>>, result: Option<Vec<String>>) -> bool {
    match result {
        None => exists|i: int| 0 <= i < observed.len() && (#[trigger] observed[i]).is_none(),
        Some(keys) => keys@.len() == observed.len()
            && forall|i: int| 0 <= i < observed.len() ==> (#[trigger] observed[i]).is_some()
                && keys@[i]@ == observed[i]->Some_0@,
    }
}

}
