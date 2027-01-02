use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn connection_receipt_id_rule<E>(expected: &str, received: &str, refusal: E, result: Result<(), E>) -> bool {
    if expected@ == received@ { result == Ok(()) } else { result == Err(refusal) }
}

pub open spec fn connection_receipt_text_rule(status: &str, label: Option<&str>, result: bool) -> bool {
    result == (1 <= status.spec_bytes().len() <= 64 &&
        (forall |label_value: &str| label == Some(label_value) ==> label_value.spec_bytes().len() <= 256))
}

pub open spec fn setup_token_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95 || byte == 46
}

pub open spec fn connection_setup_token_rule(bytes: Seq<u8>, offset: usize, result: bool) -> bool {
    result == (offset < bytes.len() && forall |i: int| offset <= i < bytes.len() ==> setup_token_byte(#[trigger] bytes[i]))
}

pub open spec fn connection_setup_prefix_rule(bytes: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() > prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> bytes[i] == #[trigger] prefix[i])
        && forall |i: int| prefix.len() <= i < bytes.len() ==> setup_token_byte(#[trigger] bytes[i]))
}

pub open spec fn setup_prefix_at(bytes: Seq<u8>, prefix: String) -> bool {
    connection_setup_prefix_rule(bytes, vstd::utf8::encode_utf8(prefix@), true)
}

pub open spec fn setup_prefix_membership(bytes: Seq<u8>, prefixes: Seq<String>) -> bool {
    exists |i: int| 0 <= i < prefixes.len() && setup_prefix_at(bytes, #[trigger] prefixes[i])
}

pub open spec fn connection_setup_url_rule(url: SetupUrl, result: bool) -> bool {
    let outside_base = !setup_prefix_membership(vstd::utf8::encode_utf8(url.original@), url.prefixes@)
        || url.original@ != url.canonical@;
    let decorated = url.username@.len() > 0 || url.has_password || url.has_query || url.has_fragment;
    result == !(outside_base || decorated)
}

pub open spec fn connection_target_url_rule(scheme: &str, username: &str, has_password: bool, result: bool) -> bool {
    result == (scheme@ == "https"@ && username@.len() == 0 && !has_password)
}

pub open spec fn connection_validation_rule(
    reference: &str, status: &str, label: Option<&str>,
    setup: Option<Result<SetupUrl<'_>, ()>>, target: Option<Result<TargetUrl<'_>, ()>>,
    result: Result<(), ConnectionIssue>,
) -> bool {
    let reference_ok = super::target_text::connection_reference_rule(reference, (), Ok(()));
    let text_ok = connection_receipt_text_rule(status, label, true);
    let setup_parsed = !(setup matches Some(Err(_)));
    let setup_ok = match setup {
        Some(Ok(url)) => connection_setup_url_rule(url, true),
        _ => true,
    };
    let target_parsed = !(target matches Some(Err(_)));
    let target_ok = match target {
        Some(Ok(url)) => connection_target_url_rule(url.scheme, url.username, url.has_password, true),
        _ => true,
    };
    if !reference_ok {
        result == Err(ConnectionIssue::Reference)
    } else if !text_ok {
        result == Err(ConnectionIssue::Text)
    } else if !setup_parsed {
        result == Err(ConnectionIssue::SetupParse)
    } else if !setup_ok {
        result == Err(ConnectionIssue::SetupPolicy)
    } else if !target_parsed {
        result == Err(ConnectionIssue::TargetParse)
    } else if !target_ok {
        result == Err(ConnectionIssue::TargetPolicy)
    } else {
        result == Ok(())
    }
}

pub open spec fn connection_census_rule(complete: bool, connections: u64, channels: u64, result: Option<(u64, u64)>) -> bool {
    (complete ==> result == Some((connections, channels))) && (!complete ==> result is None)
}

pub open spec fn connection_callback_rule(expected: Option<&str>, received: &str, result: bool) -> bool {
    result == (super::audit::field_text(expected) == Some(received@))
}

pub open spec fn callback_matches_at(expected: Option<String>, received: &str) -> bool {
    expected matches Some(value) && value@ == received@
}

pub open spec fn callback_url_membership(expected: Seq<Option<String>>, received: &str) -> bool {
    exists |i: int| 0 <= i < expected.len() && callback_matches_at(#[trigger] expected[i], received)
}

pub open spec fn connection_ready_rule(status: &str, result: bool) -> bool {
    result == (status@ == "ready"@)
}

pub open spec fn connection_page_count_rule(fetched: u8, result: bool) -> bool {
    result == (fetched <= 19)
}

pub open spec fn endpoint_segment_rule(id: &str, result: bool) -> bool {
    result == !set!["."@, ".."@].contains(id@)
}

pub open spec fn channel_advance_rule(update: ChannelAdvance, result: bool) -> bool {
    let agent = super::audit::field_text(update.expected_agent_hash);
    let same_key = match update.expected_key_id {
        Some(key) => key@ == update.observed_key_id@,
        None => update.observed_key_id@.len() == 0,
    };
    let observed_routes = update.observed_routes@;
    let same_routes = match update.expected_route {
        Some(route) => observed_routes.len() == 1 && observed_routes[0]@ == route@,
        None => observed_routes.len() == 0,
    };
    result == (update.old_version < update.observed_version
        && agent == Some(update.observed_agent_hash@) && same_key && same_routes)
}

}
