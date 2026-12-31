use cma_conversation_service::media_continuations::attestation_policy::*;

verus! {

pub fn parent_lookup_preserves_binding_and_index(binding: bool, index: u8) {
    let arbitrary = parent_lookup_allowed(binding, index);
    let last = parent_lookup_allowed(true, 31);
    let outside = parent_lookup_allowed(true, 32);
    let foreign = parent_lookup_allowed(false, 0);
    assert((arbitrary ==> binding && index < 32) && last && !outside && !foreign); // checks parent_lookup_rule with parent_lookup_preserves_binding_and_index in attestation_requires_exact_source_and_bounded_messages
}

pub fn parent_binding_is_exact(requested: &str, granted: &str) {
    let arbitrary = parent_binding_matches(requested, granted);
    let same = parent_binding_matches("binding", "binding");
    let foreign = parent_binding_matches("x", "binding");
    proof { reveal_strlit("binding"); reveal_strlit("x"); }
    assert((arbitrary ==> requested@ == granted@) && same && !foreign); // checks parent_binding_rule with parent_binding_is_exact in attestation_requires_exact_source_and_bounded_messages
}

pub fn media_binding_grant_requires_the_exact_current_proof(proof: &u64) {
    let exact = exact_media_binding_grant("binding", Some(("binding", proof)));
    let different = exact_media_binding_grant("binding", Some(("other", proof)));
    let absent = exact_media_binding_grant("binding", None::<(&str, &u64)>);
    proof { reveal_strlit("binding"); reveal_strlit("other"); }
    assert(exact == Some(proof) && different is None && absent is None); // checks exact_media_binding_grant_rule with media_binding_grant_requires_the_exact_current_proof in media_parent_requires_the_exact_current_binding_grant
}

pub fn retained_activity_requires_exact_reference() {
    let expected = ExpectedActivity { event_id: "event", channel_id: "channel", conversation_id: "conversation", reference: "original" };
    let same = RetainedActivity { kind: Some("message"), has_attachment_source: true, event_id: Some("event"), channel_id: Some("channel"), conversation_id: Some("conversation"), reference: Some("original") };
    let other = RetainedActivity { reference: Some("x"), ..same };
    let same = activity_attestation_matches(expected, same);
    let other = activity_attestation_matches(ExpectedActivity { event_id: "event", channel_id: "channel", conversation_id: "conversation", reference: "original" }, other);
    proof { reveal_strlit("original"); reveal_strlit("x"); }
    assert(same && !other); // checks activity_attestation_rule with retained_activity_requires_exact_reference in attestation_requires_exact_source_and_bounded_messages
}

pub fn absent_content_length_does_not_remove_cumulative_cap(received: usize, added: usize) {
    let arbitrary = attestation_action(AttestationObservation::Chunk { received, added });
    let no_length = attestation_action(AttestationObservation::Headers { status: 200, content_length: None });
    let last = attestation_action(AttestationObservation::Chunk { received: 16_383, added: 1 });
    let too_much = attestation_action(AttestationObservation::Chunk { received: 16_384, added: 1 });
    let request = attestation_action(AttestationObservation::RequestLength(16_385));
    let revoked = attestation_action(AttestationObservation::CurrentFlag(false));
    assert((arbitrary is Continue ==> received as int + added as int <= 16384) && no_length is Continue && last is Continue && too_much is Unavailable && request is Invalid && revoked is Forbidden); // checks attestation_action_rule with absent_content_length_does_not_remove_cumulative_cap in attestation_requires_exact_source_and_bounded_messages
}

pub fn configured_gateway_refuses_credentials_and_queries(scheme: &str, username: &str, password: bool, query: bool, fragment: bool) {
    let arbitrary = gateway_origin_is_allowed(scheme, username, password, query, fragment);
    let secure = gateway_origin_is_allowed("https", "", false, false, false);
    let query_origin = gateway_origin_is_allowed("https", "", false, true, false);
    let credential_origin = gateway_origin_is_allowed("http", "user", false, false, false);
    proof { reveal_strlit(""); reveal_strlit("user"); }
    assert((arbitrary ==> username@.len() == 0 && !password && !query && !fragment) && secure && !query_origin && !credential_origin); // checks gateway_origin_rule with configured_gateway_refuses_credentials_and_queries in attestation_requires_exact_source_and_bounded_messages
}

} // verus!
