verus! {

pub open spec fn parent_lookup_rule(binding_credential: bool, index: u8, result: bool) -> bool {
    &&& result ==> binding_credential
    &&& result ==> index < 32
    &&& binding_credential && index < 32 ==> result
}

pub open spec fn parent_binding_rule(requested: &str, granted: &str, result: bool) -> bool {
    &&& result ==> requested@ == granted@
    &&& requested@ == granted@ ==> result
}

pub open spec fn exact_media_binding_grant_rule<Proof>(
    requested: &str,
    granted: Option<(&str, &Proof)>,
    proof: Option<&Proof>,
) -> bool {
    match granted {
        None => proof is None,
        Some((id, original)) => {
            if id@ == requested@ { proof == Some(original) } else { proof is None }
        }
    }
}

pub open spec fn exact_observed_text(observed: Option<&str>, expected: &str) -> bool {
    match observed { Some(actual) => actual@ == expected@, None => false }
}

pub open spec fn activity_attestation_rule(expected: &ExpectedActivity, observed: &RetainedActivity, result: bool) -> bool {
    let available = observed.has_attachment_source
        && (exact_observed_text(observed.kind, "message") || exact_observed_text(observed.kind, "event"));
    let same_conversation = exact_observed_text(observed.channel_id, expected.channel_id)
        && exact_observed_text(observed.conversation_id, expected.conversation_id);
    let same_event = exact_observed_text(observed.event_id, expected.event_id);
    let same_reference = exact_observed_text(observed.reference, expected.reference);
    &&& result ==> available && same_conversation && same_event
    &&& result ==> same_reference
    &&& available && same_conversation && same_event && same_reference ==> result
}

pub open spec fn attestation_action_rule(observed: AttestationObservation, result: AttestationAction) -> bool {
    let invalid_request = match observed { AttestationObservation::RequestLength(len) => len > 16384, _ => false };
    let revoked = match observed { AttestationObservation::CurrentFlag(current) => !current, _ => false };
    let bad_headers = match observed {
        AttestationObservation::Headers { status, content_length } => status != 200 || match content_length {
            Some(length) => length > 16384,
            None => false,
        },
        _ => false,
    };
    let bad_chunk = match observed {
        AttestationObservation::Chunk { received, added } => received as int + added as int > 16384,
        _ => false,
    };
    &&& result is Invalid ==> invalid_request
    &&& result is Forbidden ==> revoked
    &&& result is Unavailable ==> bad_headers || bad_chunk
    &&& result is Continue ==> !(invalid_request || revoked || bad_headers)
    &&& result is Continue ==> !bad_chunk
}

pub open spec fn gateway_origin_rule(scheme: &str, username: &str, has_password: bool, has_query: bool, has_fragment: bool, result: bool) -> bool {
    let web_origin = scheme@ == "http"@ || scheme@ == "https"@;
    let decorations = username@.len() != 0 || has_password || has_query || has_fragment;
    &&& result ==> web_origin
    &&& result ==> !decorations
    &&& web_origin && !decorations ==> result
}

} // verus!
