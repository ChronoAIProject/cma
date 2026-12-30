use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn channel_owner_wire_rule(owner: ChannelOwner, result: ChannelOwnerWire) -> bool {
    match owner {
        ChannelOwner::Person => result.kind@ == "human"@ && result.header is None,
        ChannelOwner::Organization(subject) => {
            &&& result.kind@ == "organization"@
            &&& (result.header matches Some((header, value))
                && header@ == "X-CMAEG-Owner"@ && value@ == subject@)
        },
    }
}

pub open spec fn owned_channel_rule(
    owner: ChannelOwner, record: &str, subject: &str, provider: &str, connection: Option<&str>,
    observed: ChannelReadback, result: bool,
) -> bool {
    let expected_kind = if owner is Person { "human"@ } else { "organization"@ };
    let definition = observed.definition;
    let record_matches = (observed.record_id@, definition.record_id@) == (record@, record@);
    let identity_matches = (definition.owner_kind@, definition.owner@, definition.provider@)
        == (expected_kind, subject@, provider@);
    let mode_matches = super::same_connection(definition.connection_ref, connection)
        && (connection is None ==> observed.relay_count == 1);
    let level_matches = observed.level.spec_bytes().len() == 2
        && observed.level.spec_bytes()[0] == b'l'
        && b'1' <= observed.level.spec_bytes()[1] <= b'5';
    result == (record_matches && identity_matches && mode_matches && level_matches
        && 1 <= observed.channel_id.spec_bytes().len() <= 512 && observed.version > 0)
}

pub open spec fn observed_channel_route_rule<T>(
    connection: Option<&str>, issuer: &str, relay: Option<ChannelRelay<T>>, result: ChannelRoute<T>,
) -> bool {
    let allowed = |source: ChannelRelay<T>| source.kind@ == "nyxid_relay"@
        && source.issuer@ == issuer@
        && set!["telegram"@, "telegram-new"@].contains(source.platform@);
    match result {
        ChannelRoute::Connection => connection is Some,
        ChannelRoute::Relay(route) => connection is None
            && (relay matches Some(source) && allowed(source) && route == source.route),
        ChannelRoute::Refused => connection is None && !(relay matches Some(source) && allowed(source)),
    }
}

pub open spec fn channel_endpoint_pair_rule(
    expected_callback: Option<&str>, expected_event: Option<&str>, callback: &str, event: &str,
    result: bool,
) -> bool {
    result == match (expected_callback, expected_event) {
        (Some(url), Some(events)) => url@ == callback@ && events@ == event@,
        _ => false,
    }
}

}
