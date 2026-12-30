use vstd::prelude::proof;

verus! {

pub open spec fn setup_continuation_reference_rule(reference: Seq<u8>, result: bool) -> bool {
    result <==> super::provider_keys::key_prefix_at(
        reference, 0, seq![b'c', b'm', b'a', b'1', b'.', b'c', b'o', b'n', b't', b'.'],
    )
}

pub open spec fn continuation_binding_rule(
    linked: &str, requested: &str, configured: &str, result: bool,
) -> bool {
    result <==> (linked@ == requested@ && configured@ == requested@)
}

pub open spec fn continuation_route_rule(
    current: ContinuationRoute, retained: ContinuationRoute, result: bool,
) -> bool {
    let current_route = (current.generation, current.agent@, current.worktree@, current.conversation@);
    let retained_route = (retained.generation, retained.agent@, retained.worktree@, retained.conversation@);
    result <==> current_route == retained_route
}

pub open spec fn continuation_event_identity_rule(
    current: ContinuationEventIdentity, retained: ContinuationEventIdentity, result: bool,
) -> bool {
    let current_identity = (
        super::audit::field_text(current.provider_conversation), current.source@,
        current.conversation@, current.event@, current.reference@,
    );
    let retained_identity = (
        super::audit::field_text(retained.provider_conversation), retained.source@,
        retained.conversation@, retained.event@, retained.reference@,
    );
    result <==> current_identity == retained_identity
}

pub open spec fn continuation_timestamp_rule(
    payload_matches: bool, timestamp: Option<&str>, result: Option<&str>,
) -> bool {
    match result {
        Some(value) => payload_matches && super::audit::field_text(timestamp) == Some(value@),
        None => !payload_matches || timestamp is None,
    }
}

}
