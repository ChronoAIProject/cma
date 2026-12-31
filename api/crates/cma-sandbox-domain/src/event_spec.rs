verus! {

pub open spec fn check_event_identity_rule(
    resource_id: &str, sequence: u64, result: Result<(), CoreError>,
) -> bool {
    let nonblank = exists|i: int| 0 <= i < resource_id@.len()
        && !(#[trigger] resource_id@[i]).is_whitespace();
    match result {
        Ok(()) => nonblank && sequence > 0,
        Err(CoreError::InvalidRequest(text)) => (!nonblank || sequence == 0)
            && text@ == "an event requires a resource id and positive sequence"@,
        _ => false,
    }
}

pub open spec fn dated_event_rule(
    resource_id: String, sequence: u64, at: String, kind: EventKind, event: Event,
) -> bool {
    &&& (event.resource_id@, event.sequence, event.at@) == (resource_id@, sequence, at@)
    &&& event.kind == kind
}

} // verus!
