#[path = "owner_grant_fence_client.rs"]
mod owner_grant_fence_client;

#[path = "account_access_client.rs"]
mod account_access_client;
#[path = "access_offer_client.rs"]
mod access_offer_client;
#[path = "access_browser_client.rs"]
mod access_browser_client;
#[path = "access_renewal_client.rs"]
mod access_renewal_client;
mod renewal_checks_client;
#[path = "notification_credential_client.rs"]
mod notification_credential_client;
mod credit_hint_client;

#[path = "access_consent_client.rs"]
mod access_consent_client;

#[path = "service_connection_client.rs"]
mod service_connection_client;

#[path = "consent_guidance_client.rs"]
mod consent_guidance_client;

#[path = "consent_targets_client.rs"]
mod consent_targets_client;

#[path = "owner_refusal_client.rs"]
mod owner_refusal_client;

#[path = "access_retirement_client.rs"]
mod access_retirement_client;
#[path = "access_gap_client.rs"]
mod access_gap_client;
#[path = "access_publication_client.rs"]
mod access_publication_client;

#[path = "person_access_client.rs"]
mod person_access_client;

#[path = "access_request_client.rs"]
mod access_request_client;

#[path = "bearer_client.rs"]
mod bearer_client;

#[path = "browser_deadline_client.rs"]
mod browser_deadline_client;

use cma_auth::{
    actor_rules::*, credential_claims::*, custody_rules::*, fencing::*, permissions::*,
    redirect_rules::*, rules::*, standing_rules::*,
};
use cma_types::{Capability, StoreError, SubjectId};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

spec fn has_non_identifier_byte(bytes: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte < 45 || byte == 47 || (58 <= byte <= 64) || (91 <= byte <= 94)
            || byte == 96 || byte > 122
    }
}

pub fn check_counter(value: u64) {
    let counter = increment_auth_counter(value);
    assert(counter.is_some() == (value < 9_223_372_036_854_775_807)); // checks auth_counter_rule with check_counter in stored_authority_counters_fit_a_signed_bson_integer
    assert(counter.is_some() ==> counter->Some_0 as int == value as int + 1);
}

pub fn check_browser_expiry(remaining: Option<u128>) {
    let live = browser_expiry_is_live(remaining);
    proof {
        if remaining.is_some() && remaining != Some(0u128) {
            let nanos = remaining->Some_0;
            assert(remaining == Some(nanos) && nanos > 0);
            assert(exists |nanos: u128| remaining == Some(nanos) && nanos > 0);
        }
    }
    assert(live == (remaining.is_some() && remaining != Some(0u128))); // checks browser_expiry_rule with check_browser_expiry in browser_logins_expire_at_the_deadline
}

pub fn check_provider_key_id(value: &str) {
    let accepted = valid_provider_key_id(value);
    let ghost bytes = value.spec_bytes();
    assert(accepted == (bytes.len() > 0 && bytes.len() < 257 && !has_non_identifier_byte(bytes))); // checks provider_key_id_rule with check_provider_key_id in provider_key_identifiers_follow_the_ascii_alphabet_and_byte_limit
}

pub fn check_scope_key_ids(ids: &[String]) {
    let accepted = scope_key_ids_valid(ids);
    let ghost invalid = exists |i: int| 0 <= i < ids@.len() && {
        let bytes = vstd::utf8::encode_utf8((#[trigger] ids@[i])@);
        bytes.len() == 0 || bytes.len() > 256 || has_non_identifier_byte(bytes)
    };
    let ghost duplicate = exists |i: int, j: int| #![trigger ids@[i], ids@[j]]
        0 <= i < j < ids@.len() && ids@[i]@ == ids@[j]@;
    assert(accepted == (ids@.len() <= 1000 && !invalid && !duplicate)); // checks scope_key_ids_rule with check_scope_key_ids in scope_key_ids_require_a_distinct_valid_list
}

pub fn scope_key_id_examples(first: String, second: String, bad: String)
    requires
        provider_key_id_rule(vstd::utf8::encode_utf8(first@)),
        provider_key_id_rule(vstd::utf8::encode_utf8(second@)),
        first@ != second@,
        !provider_key_id_rule(vstd::utf8::encode_utf8(bad@)),
{
    let empty_ok = scope_key_ids_valid(&[]);
    assert(empty_ok);
    let one = [first.clone()];
    let one_ok = scope_key_ids_valid(&one);
    assert(one_ok);
    let several = [first.clone(), second.clone()];
    let several_ok = scope_key_ids_valid(&several);
    assert(several_ok);
    let invalid_tail = [first.clone(), second.clone(), bad.clone()];
    let invalid_tail_ok = scope_key_ids_valid(&invalid_tail);
    assert(!invalid_tail_ok);
    let invalid_head = [bad, first.clone(), second.clone()];
    let invalid_head_ok = scope_key_ids_valid(&invalid_head);
    assert(!invalid_head_ok);
    let repeated = [first.clone(), second, first];
    let repeated_ok = scope_key_ids_valid(&repeated);
    assert(!repeated_ok);
}

pub fn check_identifier_bytes(value: &str) {
    let accepted = valid_identifier_bytes(value);
    assert(accepted == !has_non_identifier_byte(value.spec_bytes())); // checks identifier_bytes_rule with check_identifier_bytes in identifier_alphabet_has_no_length_condition
}

pub fn check_identifier_byte() {
    assert(identifier_byte_rule(b'.')); // checks identifier_byte_rule with check_identifier_byte in identifier_alphabet_has_no_length_condition closure of rules::valid_identifier_bytes
    assert(!identifier_byte_rule(b'/'));
}

pub fn check_issued_token(value: &str) {
    let accepted = is_issued_token_format(value);
    let ghost bytes = value.spec_bytes();
    let ghost every_byte_is_hex = forall |i: int| 0 <= i < bytes.len() ==> {
        let b = #[trigger] bytes[i];
        (48 <= b && b < 58) || (65 <= b && b < 71) || (97 <= b && b < 103)
    };
    assert(accepted == (bytes.len() == 64 && every_byte_is_hex)); // checks issued_token_rule with check_issued_token in issued_token_shape_requires_sixty_four_hex_bytes
    let ghost at_limit = Seq::new(64, |_: int| b'A');
    assert(issued_token_rule(at_limit));
    let ghost too_short = Seq::new(63, |_: int| b'A');
    assert(!issued_token_rule(too_short));
}

pub fn check_token_byte() {
    assert(token_byte_rule(b'F')); // checks token_byte_rule with check_token_byte in issued_token_shape_requires_sixty_four_hex_bytes closure of rules::is_issued_token_format
    assert(!token_byte_rule(b'G'));
}

pub fn check_redirect_segment(value: &str) {
    let accepted = opaque_path_segment(value);
    let ghost bytes = value.spec_bytes();
    let ghost disallowed = exists |i: int| 0 <= i < bytes.len()
        && !redirect_byte_rule(#[trigger] bytes[i]);
    assert(accepted == (bytes.len() > 0 && !(bytes =~= seq![46u8]) && !(bytes =~= seq![46u8, 46u8]) && !disallowed)); // checks redirect_segment_rule with check_redirect_segment in redirect_segments_are_nonempty_opaque_names
    let ghost unreserved = seq![b'~'];
    proof {
        assert(unreserved[0] == b'~');
        assert forall |i: int| 0 <= i < unreserved.len() implies redirect_byte_rule(#[trigger] unreserved[i]) by {}
    }
    assert(redirect_segment_rule(unreserved));
    assert(!redirect_segment_rule(seq![]));
    assert(!redirect_segment_rule(seq![b'.']));
    assert(!redirect_segment_rule(seq![b'.', b'.']));
}

pub fn check_redirect_byte() {
    assert(redirect_byte_rule(b'~')); // checks redirect_byte_rule with check_redirect_byte in redirect_segments_are_nonempty_opaque_names closure of rules::opaque_path_segment
    assert(!redirect_byte_rule(b'/'));
}

pub fn check_confirmation_budget(value: u8) {
    let allowed = confirmation_budget_available(value);
    assert(allowed == (value <= 4)); // checks confirmation_budget_rule with check_confirmation_budget in fifth_failed_confirmation_exhausts_the_budget
}

pub fn check_worker_permissions(audit: bool, write: bool, bindings: bool, records: bool) {
    let allowed = worker_permissions_allow(audit, write, bindings, records);
    assert(!allowed == (!bindings || !records || (audit && !write))); // checks worker_permission_rule with check_worker_permissions in worker_requires_both_capabilities_and_audit_write_requires_its_permission
}

pub fn check_browser_origin(origin: Option<&str>, extra_header: bool, configured: &[String]) {
    let accepted = browser_origin_is_allowed(origin, extra_header, configured);
    let ghost absent = match origin {
        None => true,
        Some(origin) => forall |i: int| 0 <= i < configured@.len()
            ==> !(#[trigger] configured@[i]@ =~= origin@),
    };
    assert(!accepted == (extra_header || absent)); // checks browser_origin_rule with check_browser_origin in browser_origin_must_be_single_and_exactly_configured
}

pub fn check_origin_name(origin: &str, candidate: &String) {
    assert(origin_name_rule(origin, candidate) == (origin@ == candidate@)); // checks origin_name_rule with check_origin_name in browser_origin_must_be_single_and_exactly_configured closure of rules::browser_origin_is_allowed
}

pub fn check_bearer_expiry(expiry: Option<(u64, u32)>) {
    let accepted = bearer_expiry_is_storable(expiry);
    let ghost refused = expiry.is_some() && {
        let (seconds, nanos) = expiry->Some_0;
        seconds == 0 || nanos != 0 || seconds >= 9_223_372_036_854_776
    };
    assert(!accepted == refused); // checks bearer_expiry_rule with check_bearer_expiry in bearer_custody_accepts_only_representable_whole_second_expiry
}

pub fn check_proxy_grant_lengths(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) {
    let accepted = proxy_grant_lengths_are_valid(issuer, service, assertion, subject, incarnation);
    let ghost rejected =
        issuer == 0 || service == 0 || assertion == 0 || subject == 0 || incarnation == 0
        || issuer > 2048 || service > 256 || assertion > 256 || subject > 256 || incarnation > 256;
    assert(!accepted == rejected); // checks proxy_grant_length_rule with check_proxy_grant_lengths in proxy_grants_validate_stored_field_bounds_and_identity
}

pub fn check_counter_exhaustion(value: u64) {
    let result = next_auth_counter(value);
    let ghost expected = match &result {
        Ok(next) => value < 9_223_372_036_854_775_807 && *next as int == 1 + value as int,
        Err(StoreError::Malformed(detail)) => value >= 9_223_372_036_854_775_807
            && detail@ == "subject auth counter exhausted"@,
        _ => false,
    };
    assert(expected); // checks counter_exhaustion_rule with check_counter_exhaustion in stored_authority_counters_fit_a_signed_bson_integer
}

pub fn check_subject_fencing(state: &SubjectFencing) {
    let result = state.validate();
    let ghost invalid_lease = match state.refresh_lease {
        Some(lease) => !lease.has_tokens || !lease.holder_has_text || !lease.after_epoch,
        None => false,
    };
    let ghost invalid_counters = state.token_generation == 0
        || state.token_generation > state.revision || state.revision > 9_223_372_036_854_775_807;
    let ghost reject = !state.incarnation_has_text || invalid_lease || invalid_counters;
    let ghost expected = match &result {
        Ok(()) => !reject,
        Err(StoreError::Malformed(detail)) => reject && detail@ == "subject auth fencing is invalid"@,
        _ => false,
    };
    let ghost first_record = SubjectFencing {
        incarnation_has_text: true,
        revision: 1,
        token_generation: 1,
        refresh_lease: None,
    };
    assert(expected && subject_fencing_rule(&first_record, Ok(()))); // checks subject_fencing_rule with check_subject_fencing in stored_subject_requires_ordered_counters_and_refresh_custody
}

pub fn check_subject_replacement(state: &SubjectFencing, previous: u64) {
    let result = state.validate_replacement(previous);
    let ghost code: int = match &result {
        Ok(()) => 0,
        Err(StoreError::Malformed(detail)) => {
            if detail@ == "subject auth fencing is invalid"@ {
                1
            } else if detail@ == "subject auth counter exhausted"@ {
                2
            } else if detail@ == "subject auth revision must advance once"@ {
                3
            } else {
                4
            }
        },
        _ => 4,
    };
    let ghost expected: int = if !subject_fencing_valid(state) {
        1
    } else if previous >= 9_223_372_036_854_775_807 {
        2
    } else if state.revision as int != 1 + previous as int {
        3
    } else {
        0
    };
    assert(code == expected); // checks subject_replacement_rule with check_subject_replacement in subject_replacement_preserves_refusal_priority_and_advances_once
}

pub fn check_agent_key_prefix(value: &str) {
    let accepted = is_agent_key(value);
    let ghost bytes = value.spec_bytes();
    let ghost v1 = seq![110u8, 121u8, 120u8, 95u8];
    let ghost v2 = seq![110u8, 121u8, 120u8, 105u8, 100u8, 95u8, 97u8, 103u8, 95u8];
    let ghost early_match = bytes.len() >= 4 && bytes.take(4) =~= v1;
    let ghost later_match = bytes.len() >= 9 && bytes.take(9) =~= v2;
    assert(accepted == (early_match || later_match)); // checks agent_key_prefix_rule with check_agent_key_prefix in agent_key_namespaces_are_checked_as_exact_prefixes
}


pub fn check_permission_grants() {
    let personal = grants_for_permission("*");
    assert(!personal@.contains(Capability::ConfigurePlatform)); // checks permission_grants_rule with check_permission_grants in provider_wildcards_grant_only_their_literal_sets
    assert(personal@.contains(Capability::UseOwnSandboxes));
    let product = grants_for_permission("cma:*");
    assert(product@.contains(Capability::ConfigurePlatform));
    assert(!product@.contains(Capability::UseBindingConversations));
}

pub fn check_permission_append(grants: &mut Vec<Capability>) {
    let ghost original = grants@;
    append_permission_grants(grants, "cma:admin:sandboxes");
    assert(grants@.take(original.len() as int) =~= original);
    assert(grants@.skip(original.len() as int).contains(Capability::ReadRuntimeInventory)); // checks permission_append_rule with check_permission_append in provider_wildcards_grant_only_their_literal_sets
    assert(grants@.skip(original.len() as int).contains(Capability::ReadAllSandboxes));
}

pub fn check_claim_slot() {
    let relay = claim_bit("relay");
    assert(restriction_names()[0]@ =~= "relay"@);
    assert(relay == Some((0u32, true))); // checks claim_slot_rule with check_claim_slot in jwt_claim_authority_has_distinct_restriction_classes
    let actor = claim_bit("act");
    assert(restriction_names()[10]@ =~= "act"@);
    assert(actor == Some((10u32, false)));
    let unrecognized = claim_bit("unrecognized");
    assert(unrecognized.is_none());
}

pub fn check_ambient_claims() {
    let claims = JwtClaims { token_type: TokenType::Access, restricted: 128 };
    let permitted = claims.permits_ambient();
    assert(!permitted); // checks ambient_claims_rule with check_ambient_claims in jwt_claim_authority_has_distinct_restriction_classes
    let claims = JwtClaims { token_type: TokenType::Other, restricted: 256 };
    let permitted = claims.permits_ambient();
    assert(permitted);
}

pub fn check_personal_claims() {
    let claims = JwtClaims { token_type: TokenType::Access, restricted: 1024 };
    let permitted = claims.permits_personal();
    assert(!permitted); // checks personal_claims_rule with check_personal_claims in jwt_claim_authority_has_distinct_restriction_classes
    let claims = JwtClaims { token_type: TokenType::Other, restricted: 2048 };
    let permitted = claims.permits_personal();
    assert(permitted);
}

pub fn check_command_claims() {
    let claims = JwtClaims { token_type: TokenType::Access, restricted: 524288 };
    let permitted = claims.permits_independent_commands();
    assert(!permitted); // checks command_claims_rule with check_command_claims in jwt_claim_authority_has_distinct_restriction_classes
    let claims = JwtClaims { token_type: TokenType::Access, restricted: 0 };
    let permitted = claims.permits_independent_commands();
    assert(permitted);
}

pub fn check_token_type() {
    let resource = classify_token_type(Some("resource_request"));
    assert(resource == TokenType::RestrictedAmbient); // checks token_type_rule with check_token_type in jwt_claim_authority_has_distinct_restriction_classes
    let access = classify_token_type(Some("access"));
    assert(access == TokenType::Access);
    let unknown = classify_token_type(None);
    assert(unknown == TokenType::Other);
}


pub fn check_bearer_fields(fields: &BearerCustodyFields) {
    let result = fields.validate();
    assert(!fields.subject_has_text ==> match result { Err(StoreError::Malformed(detail)) => detail@ =~= "API bearer custody identity is invalid"@, _ => false });
    assert(result.is_ok() ==> fields.credential@.len() == 64); // checks bearer_fields_rule with check_bearer_fields in bearer_custody_accepts_only_representable_whole_second_expiry
}

pub fn check_custody_identity(a: &[u8; 32], b: &[u8; 32]) {
    let matches = custody_identity_matches(a, b);
    assert(a@[0] != b@[0] ==> !matches); // checks custody_identity_rule with check_custody_identity in proxy_grants_validate_stored_field_bounds_and_identity
    let matches = custody_identity_matches(a, a);
    assert(matches);
}

pub fn check_invalid_bearer() {
    let error = invalid_bearer();
    assert(match error { StoreError::Malformed(detail) => detail@ =~= "API bearer custody identity is invalid"@, _ => false }); // checks malformed_bearer with check_invalid_bearer in bearer_custody_accepts_only_representable_whole_second_expiry
}

pub fn check_actor_grant(authority: &ActorAuthority) {
    let grant = authority.grant();
    assert(authority.revoked ==> grant.is_none()); // checks actor_grant_rule with check_actor_grant in active_actor_grants_preserve_identity_and_scope
    assert(grant is Some && authority.activation is BrowserConsent ==> grant->Some_0.scope is OrdinaryCma);
}

pub fn check_same_actor_authority(left: &ActorAuthority, right: &ActorAuthority, event: bool) {
    let same = left.same_active(right, event);
    assert(same ==> event); // checks same_actor_authority_rule with check_same_actor_authority in active_actor_grants_preserve_identity_and_scope
    assert(same ==> !left.revoked && !right.revoked);
}

pub fn check_link_fields(fields: &ActorLinkFacts) {
    let result = fields.validate();
    assert(result.is_ok() ==> fields.revision != 0); // checks actor_link_fields_rule with check_link_fields in actor_link_validation_checks_authority_before_later_evidence
}

pub fn check_browser_consent(facts: &BrowserConsentFacts) {
    let result = facts.validate();
    assert(result.is_ok() ==> facts.review_revision != 0); // checks browser_consent_rule with check_browser_consent in actor_link_validation_checks_authority_before_later_evidence
    assert(result.is_ok() ==> facts.review_revision <= facts.revision);
}

pub fn check_wakeup(notification: &str) {
    let invalid = validate_wakeup(false, notification);
    assert(invalid.is_err()); // checks actor_wakeup_rule with check_wakeup in actor_link_validation_checks_authority_before_later_evidence
}

pub fn check_opaque_link(value: &str) {
    let accepted = opaque(value);
    assert(accepted ==> value.spec_bytes().len() == 32); // checks actor_opaque_id with check_opaque_link in actor_link_validation_checks_authority_before_later_evidence
}


pub fn check_erasure_exception() {
    let allowed = allowed_while_erasing("POST", "/auth/logout");
    assert(allowed); // checks erasure_exception with check_erasure_exception in account_erasure_routes_and_entitlements_require_the_correct_authority
}

pub fn check_standing_gate() {
    let refusal = standing_gate("GET", "/api/v1/account/deletion", false);
    assert(refusal is RequiresOwnerSession); // checks standing_gate_rule with check_standing_gate in account_erasure_routes_and_entitlements_require_the_correct_authority
    let allow = standing_gate("POST", "/api/v1/account/deletion", true);
    assert(allow is Allow);
    let read = standing_gate("HEAD", "/auth/session", true);
    assert(read is Read);
}

pub fn check_deletion_entitlement(caller: &SubjectId) {
    let refused = includes_delete_own_account(caller, None, true);
    assert(!refused); // checks deletion_entitlement_rule with check_deletion_entitlement in account_erasure_routes_and_entitlements_require_the_correct_authority
    let allowed = includes_delete_own_account(caller, Some(caller), true);
    assert(allowed);
}

pub fn check_entitlement_name() {
    let name = wire_name(Capability::UseBindingConversations);
    assert(name@ =~= "use_binding_conversations"@); // checks entitlement_name with check_entitlement_name in account_erasure_routes_and_entitlements_require_the_correct_authority
}


pub fn check_command_routes() {
    let response = is_response_command_route("POST", Some("/api/v2/responses"));
    assert(response); // checks response_command_route with check_command_routes in post_auth_deferral_requires_exact_route_and_unbound_authority
    let direct = is_agent_command_admission_route("POST", Some("/api/v1/agents/{id}/input"));
    assert(direct); // checks agent_command_route with check_command_routes in post_auth_deferral_requires_exact_route_and_unbound_authority
}

pub fn check_sandbox_deferral() {
    let deferred = defer_sandbox_delete(true, "DELETE", Some("/api/v1/sandboxes/{id}"), false, true, true);
    assert(!deferred); // checks sandbox_deferral_rule with check_sandbox_deferral in post_auth_deferral_requires_exact_route_and_unbound_authority
}

pub fn check_direct_deferral(facts: &DirectCommandDeferral) {
    let eligible = facts.eligible();
    assert(eligible ==> facts.unbound); // checks may_check_direct_command with check_direct_deferral in post_auth_deferral_requires_exact_route_and_unbound_authority
    let defer = facts.complete(false, true);
    assert(!defer); // checks direct_command_deferral_rule with check_direct_deferral in post_auth_deferral_requires_exact_route_and_unbound_authority
}

pub fn check_redirect_text(value: &str) {
    let safe = redirect_text_is_safe(value);
    assert(value.spec_bytes().len() > 4096 ==> !safe); // checks redirect_text_rule with check_redirect_text in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
}

pub fn check_redirect_octet() {
    assert(!safe_redirect_byte(b'#')); // checks safe_redirect_byte with check_redirect_octet in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars closure of redirect_rules::redirect_text_is_safe
}

pub fn check_share_return() {
    let allowed = share_return_allowed(false, false);
    assert(!allowed); // checks share_return_rule with check_share_return in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
}

pub fn check_prefill_scalar() {
    let blocked = disallowed_task_prefill_char('\u{202e}');
    assert(blocked); // checks prefill_scalar_rule with check_prefill_scalar in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
}

pub fn check_claim_update() {
    let restricted = update_claim_flags(0, 10, false, false, true);
    assert(flag_at(restricted, 10) == 1); // checks claim_update_rule with check_claim_update in jwt_claim_authority_has_distinct_restriction_classes
    let cleared = update_claim_flags(restricted, 10, false, true, false);
    assert(flag_at(cleared, 10) == 0);
    let preserved = update_claim_flags(1024, 0, true, false, true);
    assert(((1024u32 >> 10u32) & 1u32) == 1u32) by(bit_vector);
    assert(flag_at(preserved, 10) == 1);
}


pub fn check_redirect_components(components: &[&str]) {
    let allowed = redirect_components_allowed(components, false, false);
    assert(allowed ==> !(components@.len() == 3 // checks redirect_components_rule with check_redirect_components in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
        && components@[0]@ =~= "agent-manager"@
        && components@[1]@ =~= "share"@));
}


pub fn check_form_units() {
    assert(ascii_hex_value(102) == Some(15u8)); // checks ascii_hex_value with check_form_units in prefill_percent_decoding_preserves_bytes_and_refuses_partial_units
    assert(prefill_unit(seq![43u8]) == Some((32u8, 1usize))); // checks prefill_unit with check_form_units in prefill_percent_decoding_preserves_bytes_and_refuses_partial_units
}

pub fn check_prefill_decoding(input: &[u8]) {
    let output = decode_prefill_bytes(input);
    reveal_with_fuel(decoded_prefill, 2);
    assert(input.len() == 0 ==> (output is Some && output->Some_0@.len() == 0)); // checks decoded_prefill with check_prefill_decoding in prefill_percent_decoding_preserves_bytes_and_refuses_partial_units
}

pub fn check_path_and_query(path: &str) {
    let safe = redirect_path_is_safe(path);
    assert(path.spec_bytes().len() > 256 ==> !safe); // checks redirect_path_rule with check_path_and_query in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
    let key = redirect_query_key_allowed("/bots/new", "setup");
    assert(key); // checks redirect_query_key_rule with check_path_and_query in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
}

pub fn check_prefill_lengths() {
    let encoded = prefill_encoded_length_allowed(2049);
    assert(!encoded); // checks prefill_encoded_length_rule with check_prefill_lengths in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
    let text = prefill_text_length_allowed(513);
    assert(!text); // checks prefill_text_length_rule with check_prefill_lengths in redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars
}


pub fn check_actor_origin(facts: &ActorOriginFacts) {
    let result = facts.validate();
    assert(result.is_ok() ==> facts.event_channel@ =~= facts.actor_channel@); // checks actor_origin_rule with check_actor_origin in actor_link_validation_checks_authority_before_later_evidence
}

}

use cma_auth::auth::{
    audit_grant_rule, has_required_grant, may_reverify_publication, required_audit_grant,
    required_grant_present,
};

verus! {

pub fn check_publication_retry(
    previous: u64,
    current: u64,
    exact: bool,
    usable: bool,
) {
    let result = may_reverify_publication(previous, current, exact, usable);
    assert(result == (usable && (current > previous || (current == previous && exact)))); // checks publication_retry_result with check_publication_retry in cookie_read_tests::second_sign_in_preserves_the_pending_read_of_a_live_browser
    let newer = may_reverify_publication(4, 5, false, true);
    let same_generation_replacement = may_reverify_publication(4, 4, false, true);
    assert(newer && !same_generation_replacement);
}

pub fn check_approval_consent_read(independent: Option<Option<u64>>) {
    use cma_auth::auth::owner_renewal_rules::should_read_approval_consent;
    let observed = should_read_approval_consent(independent);
    let absent = should_read_approval_consent::<u64>(None);
    let no_expiry = should_read_approval_consent::<u64>(Some(None));
    let expiring = should_read_approval_consent(Some(Some(7u64)));
    assert(!absent && no_expiry && expiring); // checks approval_consent_read_rule with check_approval_consent_read in owner_renewal::approval_evidence_uses_only_independent_credentials
    assert(observed == independent.is_some());
}

pub fn check_unavailable_token(presence: Option<bool>) {
    use cma_auth::auth::owner_renewal_rules::renewal_token_unavailable_requires_approval;
    let observed = renewal_token_unavailable_requires_approval(presence);
    let absent = renewal_token_unavailable_requires_approval(Some(false));
    let present = renewal_token_unavailable_requires_approval(Some(true));
    let unknown = renewal_token_unavailable_requires_approval(None);
    assert(absent && !present && !unknown); // checks renewal_token_unavailable_rule with check_unavailable_token in owner_renewal::unavailable_token_requires_confirmed_owner_absence
    assert(observed == (presence == Some(false)));
}

pub fn check_renewal_wake_report(outcome: Result<Result<(), u64>, u64>) {
    use cma_auth::auth::owner_renewal_rules::renewal_wake_needs_log;
    let logged = renewal_wake_needs_log(outcome);
    let completed = renewal_wake_needs_log::<u64, u64>(Ok(Ok(())));
    let failed = renewal_wake_needs_log::<u64, u64>(Ok(Err(17)));
    let timed_out = renewal_wake_needs_log::<u64, u64>(Err(19));
    assert(!completed && failed && timed_out); // checks renewal_wake_report_rule with check_renewal_wake_report in owner_renewal::wake_reports_only_incomplete_attempts
    match outcome {
        Ok(Ok(())) => assert(!logged),
        Ok(Err(_)) | Err(_) => assert(logged),
    }
}

pub fn check_renewal_consent_observation(read: Result<Option<u64>, ()>) {
    use cma_auth::auth::owner_renewal_rules::observed_renewal_consent;
    let evidence = observed_renewal_consent(read);
    let observed = observed_renewal_consent(Ok(Some(17u64)));
    let missing = observed_renewal_consent::<u64>(Ok(None));
    let unsupported = observed_renewal_consent::<u64>(Err(()));
    assert(observed == Some(17u64) && missing.is_none() && unsupported.is_none()); // checks renewal_consent_observation_rule with check_renewal_consent_observation in owner_renewal::consent_evidence_preserves_the_exact_available_value
    assert(read.is_err() ==> evidence.is_none());
    assert(read.is_ok() ==> evidence == read.unwrap());
}

pub fn check_sandbox_renewal_authority(
    approved_ms: i64,
    present: bool,
    disabled: Option<i64>,
    recorded: Option<Option<u128>>,
    grant: Option<(u128, u64)>,
) {
    use cma_auth::auth::owner_renewal_rules::{may_renew_approved_scope};
    let allowed = may_renew_approved_scope(approved_ms, present, disabled, recorded, grant);
    assert(!present || grant.is_none() || disabled == Some(approved_ms) ==> !allowed);
    let widened = may_renew_approved_scope(100, true, None, Some(Some(42)), Some((42, 101)));
    let replaced = may_renew_approved_scope(100, true, None, Some(Some(42)), Some((43, 99)));
    let legacy = may_renew_approved_scope(100, true, None, None, Some((42, 100)));
    let legacy_newer = may_renew_approved_scope(100, true, None, None, Some((42, 101)));
    let disabled = may_renew_approved_scope(100, false, None, Some(Some(42)), Some((42, 99)));
    let unobserved = may_renew_approved_scope(100, true, None, Some(None), Some((42, 99)));
    let withdrawn = may_renew_approved_scope(100, true, None, Some(Some(42)), None);
    assert(widened && !replaced && legacy && !legacy_newer && !disabled && !withdrawn && !unobserved); // checks renewal_allowed with check_sandbox_renewal_authority in owner_renewal::owner_renewal_authority_is_bound_to_current_account_and_consent
}

pub fn check_sandbox_approval_route() {
    use cma_auth::auth::owner_renewal_rules::{approval_bearer_route, ApprovalBearerRoute};
    let api_bytes = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':', b'X'];
    let personal_bytes = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':', b'X'];
    let api = api_bytes.as_slice();
    let personal = personal_bytes.as_slice();
    let ordinary = approval_bearer_route(Some(personal), None, 100, 1, 1, false, false);
    let historical = approval_bearer_route(None, None, 100, 1, 1, false, false);
    let invalid = approval_bearer_route(Some(api), Some(100), 101, 2, 1, false, false);
    let live = approval_bearer_route(Some(api), Some(100), 99, 1, 1, false, false);
    let boundary = approval_bearer_route(Some(api), Some(100), 100, 1, 1, false, false);
    let passed = approval_bearer_route(Some(api), Some(100), 101, 1, 1, false, false);
    assert(ordinary == ApprovalBearerRoute::Ordinary && historical == ApprovalBearerRoute::Ordinary);
    assert(invalid == ApprovalBearerRoute::Refused && live == ApprovalBearerRoute::Live);
    assert(boundary == ApprovalBearerRoute::Boundary && passed == ApprovalBearerRoute::Expired); // checks approval_expiry_result with check_sandbox_approval_route in owner_renewal::owner_approval_expiry_is_exclusive
}

pub fn check_renewal_retry_scope(generation: i64, floor: i64, held_generation: i64, held_floor: i64) {
    use cma_auth::auth::owner_renewal_rules::renewal_scope_matches;
    let matches = renewal_scope_matches((held_generation, held_floor), (generation, floor));
    let exact = renewal_scope_matches((1, 2), (1, 2));
    let new_floor = renewal_scope_matches((1, 2), (1, 3));
    let new_generation = renewal_scope_matches((1, 2), (2, 2));
    assert(exact && !new_floor && !new_generation); // checks renewal_scope_match_result with check_renewal_retry_scope in owner_renewal::hold_matches_only_its_original_generation_and_scope
    assert(matches == (generation == held_generation && floor == held_floor));
}

pub fn check_renewal_wake(claim_revision: i64, owner_revision: i64) {
    use cma_auth::auth::owner_renewal_rules::renewal_wake_is_current;
    let current = renewal_wake_is_current(claim_revision, owner_revision);
    let original = renewal_wake_is_current(0, 0);
    let woken = renewal_wake_is_current(0, 1);
    assert(original && !woken); // checks renewal_wake_result with check_renewal_wake in owner_renewal::an_owner_wake_invalidates_an_earlier_retry_claim
    assert(current == (claim_revision == owner_revision));
}

pub fn check_renewal_notice() {
    use cma_auth::auth::owner_renewal_rules::renewal_notice_due;
    let early = renewal_notice_due(true, false, Some(604_801), 0);
    let due = renewal_notice_due(true, false, Some(604_800), 0);
    let scope_change = renewal_notice_due(true, true, Some(604_801), 0);
    let quiet = renewal_notice_due(false, true, Some(604_800), 0);
    assert(!early && due && scope_change && !quiet); // checks renewal_notice_result with check_renewal_notice in owner_renewal::renewal_notice_has_a_seven_day_boundary_and_scope_override
}

pub fn check_renewal_hold() {
    use cma_auth::auth::owner_renewal_rules::next_renewal_hold;
    let first = next_renewal_hold(None, false, 10);
    let second = next_renewal_hold(Some((1, false)), true, 20);
    let third = next_renewal_hold(Some((2, true)), false, 30);
    let fourth = next_renewal_hold(Some((3, true)), true, 40);
    assert(first.retry_at_ms == 60_010 && second.retry_at_ms == 120_020 && third.retry_at_ms == 300_030 && fourth.retry_at_ms == 900_040); // checks renewal_hold_result with check_renewal_hold in owner_renewal::hold_delays_grow_and_notification_is_emitted_once
    assert(first.failures == 1 && !first.notice && !first.append_notice);
    assert(second.failures == 2 && second.notice && second.append_notice);
    assert(third.failures == 3 && third.notice && !third.append_notice);
    assert(fourth.failures == 4 && fourth.notice && !fourth.append_notice);
}

pub fn check_renewal_scope(required: &[String], allowed: &[String]) {
    use cma_auth::auth::owner_renewal_rules::{covered_prefix, service_is_covered};
    use cma_auth::auth::renewal_scope_covers;
    let all = renewal_scope_covers(true, required, allowed);
    assert(all); // checks renewal_scope_coverage with check_renewal_scope in owner_renewal::owner_renewal_grants_cover_every_requested_service
    let restricted = renewal_scope_covers(false, required, allowed);
    if restricted {
        proof {
            assert(covered_prefix(required@, allowed@, required@.len() as int));
            assert forall |i: int| 0 <= i < required@.len() implies
                { let required_id = #[trigger] required@[i];
                exists |j: int| 0 <= j < allowed@.len()
                    && (#[trigger] allowed@[j])@ == required_id@ }
            by {
                assert(service_is_covered(required@[i], allowed@));
            }
            if allowed@.len() == 0 && required@.len() > 0 {
                assert(service_is_covered(required@[0], allowed@));
                assert(false);
            }
        }
    }
}

pub fn check_renewal_notice_visibility() {
    use cma_auth::auth::owner_renewal_rules::renewal_notice_visible;
    let visible = renewal_notice_visible(true, Some(true));
    let paused = renewal_notice_visible(false, Some(true));
    let quiet = renewal_notice_visible(true, Some(false));
    let none = renewal_notice_visible(true, None);
    assert(visible && !paused && !quiet && !none); // checks renewal_notice_visibility with check_renewal_notice_visibility in owner_renewal::only_a_matching_active_notice_is_visible
}

pub fn check_live_approval_refusal() {
    use cma_auth::auth::owner_renewal_rules::{live_approval_refusal_should_defer, ApprovalBearerRoute};
    let live = live_approval_refusal_should_defer(ApprovalBearerRoute::Live);
    let boundary = live_approval_refusal_should_defer(ApprovalBearerRoute::Boundary);
    let expired = live_approval_refusal_should_defer(ApprovalBearerRoute::Expired);
    let invalid = live_approval_refusal_should_defer(ApprovalBearerRoute::Refused);
    let ordinary = live_approval_refusal_should_defer(ApprovalBearerRoute::Ordinary);
    assert(!live && boundary && expired && !invalid && !ordinary); // checks live_approval_refusal_result with check_live_approval_refusal in owner_renewal::a_live_read_refusal_defers_only_when_it_crosses_expiry
}

pub fn check_renewal_approval_candidate() {
    use cma_auth::auth::owner_renewal_rules::renewal_approval_can_offer_agent;
    let api_bytes = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':', b'X'];
    let ordinary_bytes = [b'a', b'p', b'i', b':', b'X'];
    let api = Some(api_bytes.as_slice());
    let accepted = renewal_approval_can_offer_agent(true, false, api);
    let pending = renewal_approval_can_offer_agent(false, false, api);
    let busy = renewal_approval_can_offer_agent(true, true, api);
    let ordinary = renewal_approval_can_offer_agent(true, false, Some(ordinary_bytes.as_slice()));
    let missing = renewal_approval_can_offer_agent(true, false, None);
    assert(accepted && !pending && !busy && !ordinary && !missing); // checks renewal_approval_candidate with check_renewal_approval_candidate in owner_renewal::only_a_settled_api_approval_offers_its_agent
}

pub fn check_renewal_agent_eligibility(
    live: bool,
    stopping: bool,
    approved: cma_auth::auth::owner_renewal_rules::RenewalAgentLineage<'_>,
    observed: cma_auth::auth::owner_renewal_rules::RenewalAgentLineage<'_>,
) {
    use cma_auth::auth::owner_renewal_rules::renewal_agent_is_original;
    let original = renewal_agent_is_original(true, false, approved, approved);
    let actual = renewal_agent_is_original(live, stopping, approved, observed);
    assert(approved.conversation.is_some() ==> original); // checks renewal_agent_eligibility with check_renewal_agent_eligibility in owner_renewal::only_the_original_live_agent_can_renew
    assert(actual ==> live && !stopping
        && approved.agent@ == observed.agent@
        && approved.sandbox@ == observed.sandbox@
        && approved.owner@ == observed.owner@
        && approved.created_at@ == observed.created_at@
        && approved.conversation.is_some() && observed.conversation.is_some()
        && approved.conversation.unwrap()@ == observed.conversation.unwrap()@);
    let exact = cma_auth::auth::owner_renewal_rules::RenewalAgentLineage {
        agent: "agt-a", sandbox: "sbx-a", owner: "a", created_at: "now", conversation: Some("one"),
    };
    let different = cma_auth::auth::owner_renewal_rules::RenewalAgentLineage {
        conversation: Some("two"), ..exact
    };
    proof {
        reveal_strlit("one");
        reveal_strlit("two");
    }
    let offered = renewal_agent_is_original(true, false, exact, exact);
    let changed = renewal_agent_is_original(true, false, exact, different);
    assert(offered && !changed);
}

pub fn check_renewal_evidence_retention(id: &str, pending: &[String]) {
    use cma_auth::auth::owner_renewal_rules::retain_renewal_approval_evidence;
    let keep_current = retain_renewal_approval_evidence(id, Some(id), pending);
    let empty: &[String] = &[];
    let drop_old = retain_renewal_approval_evidence(id, None, empty);
    assert(keep_current && !drop_old); // checks renewal_evidence_retention with check_renewal_evidence_retention in owner_renewal::evidence_keeps_current_and_pending_approval_ids
    let actual_pending = retain_renewal_approval_evidence(id, None, pending);
    assert(actual_pending == (exists |i: int| 0 <= i < pending@.len() && (#[trigger] pending@[i])@ == id@));
}

pub fn check_retained_approval_positions(pending: &[String])
    requires pending@.len() == 1, pending@[0]@ == "pending"@,
{
    use cma_auth::auth::owner_renewal_rules::retained_approval_positions;
    proof { reveal_strlit("pending"); reveal_strlit("current"); reveal_strlit("obsolete"); }
    let none = retained_approval_positions(&[], Some("current"), pending);
    let single = retained_approval_positions(&["current"], Some("current"), pending);
    let last = retained_approval_positions(&["obsolete", "pending"], Some("current"), pending);
    let both = retained_approval_positions(&["current", "obsolete", "pending"], Some("current"), pending);
    let reversed = retained_approval_positions(&["pending", "obsolete", "current"], Some("current"), pending);
    proof { reveal_with_fuel(cma_auth::auth::owner_renewal_rules::retained_approval_positions_prefix, 4); }
    assert(none@ =~= seq![] && single@ =~= seq![0usize] && last@ =~= seq![1usize] && both@ =~= seq![0usize, 2usize] && reversed@ =~= seq![0usize, 2usize]); // checks retained_approval_positions_rule with check_retained_approval_positions in owner_renewal::evidence_keeps_current_and_pending_approval_ids
}

pub fn check_renewal_parent_write() {
    use cma_auth::auth::owner_renewal_rules::renewal_parent_write_applied;
    let one = renewal_parent_write_applied(1);
    let missing = renewal_parent_write_applied(0);
    let multiple = renewal_parent_write_applied(2);
    assert(one && !missing && !multiple); // checks renewal_parent_write_result with check_renewal_parent_write in owner_renewal::approval_evidence_requires_exactly_one_parent_write
}

pub fn check_renewal_continuation() {
    use cma_auth::auth::owner_renewal_rules::{renewal_continuation, RenewalContinuation};
    let api_bytes = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':', b'X'];
    let api = Some(api_bytes.as_slice());
    let unsettled = renewal_continuation(api, false, false, true, None);
    let read = renewal_continuation(None, true, false, false, None);
    let claim = renewal_continuation(None, false, false, false, Some((true, false)));
    let hold = renewal_continuation(None, false, false, false, Some((false, true)));
    let ordinary = renewal_continuation(None, false, false, false, Some((false, false)));
    assert(unsettled == RenewalContinuation::Renew && read == RenewalContinuation::ReadMaintenance && claim == RenewalContinuation::Renew && hold == RenewalContinuation::Renew && ordinary == RenewalContinuation::Ordinary); // checks renewal_continuation_result with check_renewal_continuation in owner_renewal::same_scope_renewal_uses_either_maintenance_witness
}

pub fn check_renewal_revocation_debt() {
    use cma_auth::auth::owner_renewal_rules::renewal_revocation_debt_is_retained;
    proof {
        reveal_strlit("1");
        reveal_strlit("2");
    }
    let existing = [("key", "1")];
    let exact = renewal_revocation_debt_is_retained(("key", "1"), &existing);
    let changed = renewal_revocation_debt_is_retained(("key", "2"), &existing);
    let absent = renewal_revocation_debt_is_retained(("key", "1"), &[]);
    assert(exact && !changed && !absent); // checks renewal_revocation_debt_result with check_renewal_revocation_debt in owner_renewal::maintenance_revokes_only_the_exact_recorded_debt
}

pub fn check_audit_writer_scope(audit: bool) {
    let required = required_audit_grant(audit);
    assert(required.is_some() == audit); // checks audit_grant_rule as audit-writer-scope with check_audit_writer_scope in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
    assert(audit ==> required.unwrap()@ == "cma:gateway:audit:write"@);
}

proof fn pin_audit_writer_scope() {
    assert(audit_grant_rule(true, Some("cma:gateway:audit:write")));
    assert(!audit_grant_rule(true, None));
    assert(audit_grant_rule(false, None));
    assert(!audit_grant_rule(false, Some("cma:gateway:audit:write")));
}

}

verus! {

pub fn check_required_grant() {
    proof {
        reveal_strlit("record");
        reveal_strlit("record ");
        reveal_strlit("record  ");
        reveal_strlit("Record");
    }
    let empty: [String; 0] = [];
    let names = ["record ".to_owned(), "Record".to_owned(), "record".to_owned()];

    let unrestricted = has_required_grant(&empty, None);
    let missing = has_required_grant(&empty, Some("record"));
    let first = has_required_grant(&names, Some("record "));
    let middle = has_required_grant(&names, Some("Record"));
    let third = has_required_grant(&names, Some("record"));
    let longer = has_required_grant(&names, Some("record  "));
    assert(unrestricted && !missing && first && middle && third && !longer); // checks required_grant_present as exact-required-grant with check_required_grant in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
}

proof fn pin_required_grant_literals() {
    assert(required_grant_present(Seq::<String>::empty(), None, true));
    assert(!required_grant_present(Seq::<String>::empty(), Some("record"), true));
    assert(required_grant_present(Seq::<String>::empty(), Some("record"), false));
}

}
