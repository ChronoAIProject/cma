use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn open_session_text(session: &str) -> bool {
    1 <= session.spec_bytes().len() <= 256
}

pub open spec fn open_read_session_rule(observed: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (observed matches Some(session) && open_session_text(session))
    &&& result is Some ==> result == observed
}

pub open spec fn open_read_binding_rule(observed: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (observed matches Some(digest) && super::wire_ids::binding_digest_rule(digest.spec_bytes(), true))
    &&& result is Some ==> result == observed
}

pub open spec fn open_read_challenge_rule(observed: Option<&str>, result: Option<&str>) -> bool {
    &&& result is Some <==> (observed matches Some(challenge) && super::open_completion_challenge::open_completion_challenge_rule(challenge.spec_bytes()))
    &&& result is Some ==> result == observed
}

pub open spec fn open_read_fields_rule(
    session: Option<&str>,
    digest: Option<&str>,
    challenge: Option<&str>,
    result: Result<(&str, &str, &str), ReadOpenRefusal>,
) -> bool {
    let valid_session = session matches Some(text) && open_session_text(text);
    let valid_digest = digest matches Some(text) && super::wire_ids::binding_digest_rule(text.spec_bytes(), true);
    let valid_challenge = challenge matches Some(text)
        && super::open_completion_challenge::open_completion_challenge_rule(text.spec_bytes());
    &&& result == Err(ReadOpenRefusal::Session) <==> !valid_session
    &&& result == Err(ReadOpenRefusal::Binding) <==> valid_session && !valid_digest
    &&& result == Err(ReadOpenRefusal::Challenge) <==> valid_session && valid_digest && !valid_challenge
    &&& result is Ok <==> valid_session && valid_digest && valid_challenge
    &&& result matches Ok((id, binding, nonce)) ==>
        session == Some(id) && digest == Some(binding) && challenge == Some(nonce)
}

pub open spec fn open_binding_inventory_rule<T>(observed: &BindingInventory<'_, T>, result: Option<&[T]>) -> bool {
    &&& result is Some <==> (observed is Absent || (observed matches BindingInventory::Array(servers) && servers@.len() <= 32))
    &&& observed is Absent ==> result is Some && result->Some_0@.len() == 0
    &&& observed matches BindingInventory::Array(servers) ==> (result is Some ==> result->Some_0 == *servers)
}

pub open spec fn open_binding_encoded_rule(encoded: usize, result: bool) -> bool {
    !result <==> encoded >= 65_537
}

pub open spec fn match_sent_server_rule(sent: Option<&str>, expected: Option<&str>, result: bool) -> bool {
    result == (sent.is_none() && expected.is_none()
        || (sent matches Some(s) && expected matches Some(e) && s@ == e@))
}

pub open spec fn queued_ticket_index_rule(targets: Seq<QueuedTarget>, ticket: u64, result: Option<usize>) -> bool {
    &&& result is None <==> forall |j: int| 0 <= j < targets.len() ==> (#[trigger] targets[j]).ticket_id != ticket
    &&& result matches Some(index) ==> index < targets.len() && targets[index as int].ticket_id == ticket
        && forall |j: int| 0 <= j < index ==> (#[trigger] targets[j]).ticket_id != ticket
}


pub open spec fn name_present_and_unconfigured(requested: &str, configured: Seq<&str>) -> bool {
    forall |index: int| 0 <= index < configured.len() ==> (#[trigger] configured[index])@ != requested@
}

pub open spec fn open_server_observation_rule<T>(
    name: Option<&str>, configured: Seq<&str>, sent: Seq<(&str, &T)>, result: Option<&T>,
) -> bool {
    let eligible = name matches Some(requested) && name_present_and_unconfigured(requested, configured);
    let found = name matches Some(requested) &&
        exists |index: int| 0 <= index < sent.len() && (#[trigger] sent[index]).0@ == requested@;
    &&& result is Some <==> eligible && found
    &&& result matches Some(selected) ==> exists |index: int| 0 <= index < sent.len()
        && (#[trigger] sent[index]).1 == selected && name is Some
        && sent[index].0@ == name->Some_0@
        && forall |earlier: int| 0 <= earlier < index ==> (#[trigger] sent[earlier]).0@ != name->Some_0@
}

pub open spec fn open_queue_binding_rule(session: Option<&str>, ticket: Option<u64>, result: Option<(&str, u64)>) -> bool {
    &&& result is Some <==> session is Some && ticket is Some
    &&& result matches Some((id, number)) ==> session == Some(id) && ticket == Some(number)
}

pub open spec fn open_workspace_config_rule<T>(wanted: &str, actual: &str, config: &Option<T>, result: &Option<T>) -> bool {
    &&& wanted@ == actual@ ==> result == config
    &&& wanted@ != actual@ ==> result is None
}


pub open spec fn open_inventory_evidence_rule<T>(reply: Option<&T>, result: OpenInventoryEvidence<'_, T>) -> bool {
    match reply {
        Some(reply) => result == OpenInventoryEvidence::Read(reply),
        None => result is Refuse,
    }
}

pub open spec fn open_advance_evidence_rule<T>(config: Option<&T>, loaded_empty: bool, result: Option<&T>) -> bool {
    &&& loaded_empty ==> result == config
    &&& !loaded_empty ==> result is None
}

pub open spec fn open_ticket_reservation_rule(
    session: Option<&str>, next: u64, result: TicketReservation<'_>,
) -> bool {
    match session {
        Some(session) => result == TicketReservation::Targeted { session, ticket: next },
        None => result is Untargeted,
    }
}

pub open spec fn open_bound_probe_rule(expected: SessionVersion, cwd: &str, observed: &BoundOpenProbe<'_>, result: bool) -> bool {
    result <==> observed.exists && !observed.closing
        && (expected.instance, expected.generation) == (observed.version.instance, observed.version.generation)
        && (observed.cwd matches Some(path) && path@ == cwd@)
}

}
