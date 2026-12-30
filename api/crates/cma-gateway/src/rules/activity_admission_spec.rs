use vstd::prelude::proof;

verus! {

pub open spec fn audit_eligibility_rule(
    enabled: bool, method: &str, status: u16, identified: bool, read: bool,
    route: Option<&str>, result: bool,
) -> bool {
    let verb = set!["GET"@, "HEAD"@].contains(method@);
    let operational = match route {
        Some(route) => set!["/api/v1/sandboxes/{id}"@, "/api/v1/workspaces/{id}"@].contains(route@),
        None => false,
    };
    result == (enabled && verb && status == 200 && identified && read && operational)
}

pub open spec fn audit_retention_rule(identity: Option<u128>, result: AuditRetention) -> bool {
    let chosen = match identity { Some(id) => id % 16 == 0, None => false };
    &&& (result is Always) == (identity is None)
    &&& (result is SampledIn) == chosen
    &&& (result is SampledOut) == (identity is Some && !chosen)
}

pub open spec fn live_effect_duration_rule(remaining_nanos: Option<u128>, result: bool) -> bool {
    result == (remaining_nanos is Some && remaining_nanos != Some(0u128))
}

pub open spec fn queue_reservation_plan_rule(record: bool, bytes: bool, result: QueueReservations) -> bool {
    &&& (result is None) == !record
    &&& (result is RecordOnly) == (record && !bytes)
    &&& (result is Both) == (record && bytes)
}

pub open spec fn response_fragment_rule(
    item: Option<&str>, part: Option<&str>, text: Option<&str>, result: Option<&str>,
) -> bool {
    let output_text = super::audit::field_text(item) == Some("message"@)
        && super::audit::field_text(part) == Some("output_text"@);
    if output_text {
        super::audit::field_text(result) == super::audit::field_text(text)
    } else { result is None }
}

pub open spec fn joined_fragment_prefix(fragments: Seq<&str>, count: nat) -> Seq<char>
    decreases count
{
    if count == 0 { Seq::empty() }
    else if count == 1 { fragments[0]@ }
    else { joined_fragment_prefix(fragments, (count - 1) as nat) + "\n\n"@ + fragments[count - 1]@ }
}

pub open spec fn response_join_rule(fragments: Seq<&str>, rendered: String) -> bool {
    rendered@ == joined_fragment_prefix(fragments, fragments.len())
}

pub open spec fn queue_initialization_rule(record_limit: usize, byte_limit: usize, result: QueueInitialization) -> bool {
    result.accepting && (result.records, result.bytes) == (0usize, 0usize)
        && (result.record_limit, result.byte_limit) == (record_limit, byte_limit)
}

}
