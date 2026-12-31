#[path = "command_credential_client.rs"]
mod command_credential_client;

#[path = "actor_wakeup_client.rs"]
mod actor_wakeup_client;

#[path = "service_evidence_client.rs"]
mod service_evidence_client;

#[path = "service_consent_client.rs"]
mod service_consent_client;

#[path = "account_access_client.rs"]
mod account_access_client;

use cma_auth::{actor_rules::*, credential_claims::*, custody_rules::*, fencing::*, permissions::*, redirect_rules::*, rules::*, standing_rules::*};
use cma_types::{Capability, StoreError, SubjectId};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};
use vstd::utf8::{encode_utf8, is_ascii_chars, is_ascii_chars_encode_utf8};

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
    let sample = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    proof {
        reveal_strlit("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        reveal_strlit("");
        let characters = Seq::new(64, |_: int| 'A');
        let octets = Seq::new(64, |_: int| b'A');
        assert(sample@ =~= characters);
        assert(is_ascii_chars(characters));
        is_ascii_chars_encode_utf8(characters);
        assert(encode_utf8(characters) =~= octets);
        assert(sample.spec_bytes() =~= octets);
        assert(""@ =~= Seq::<char>::empty());
        assert("".spec_bytes().len() == 0);
    }
    let at_limit = is_issued_token_format(sample);
    let too_short = is_issued_token_format("");
    let ghost bytes = value.spec_bytes();
    let ghost every_byte_is_hex = forall |i: int| 0 <= i < bytes.len() ==> {
        let b = #[trigger] bytes[i];
        (48 <= b && b < 58) || (65 <= b && b < 71) || (97 <= b && b < 103)
    };
    assert(accepted == (bytes.len() == 64 && every_byte_is_hex) && at_limit && !too_short); // checks issued_token_rule with check_issued_token in issued_token_shape_requires_sixty_four_hex_bytes
}

pub fn check_token_byte(byte: u8) {
    let allowed = is_token_hex_byte(&byte);
    let last_letter = is_token_hex_byte(&b'F');
    let next_letter = is_token_hex_byte(&b'G');
    let ghost numeral = 48 <= byte && byte < 58;
    let ghost letter = (65 <= byte && byte < 71) || (97 <= byte && byte < 103);
    assert(allowed == (numeral || letter) && last_letter && !next_letter); // checks token_byte_rule with check_token_byte in issued_token_shape_requires_sixty_four_hex_bytes
}

pub fn check_redirect_segment(value: &str) {
    let accepted = opaque_path_segment(value);
    proof {
        reveal_strlit("~");
        reveal_strlit("");
        reveal_strlit(".");
        reveal_strlit("..");
        assert("~"@ =~= seq!['~']);
        assert(""@ =~= Seq::<char>::empty());
        assert("."@ =~= seq!['.']);
        assert(".."@ =~= seq!['.', '.']);
        assert('~' as u32 == 126 && '.' as u32 == 46);
        is_ascii_chars_encode_utf8("~"@);
        is_ascii_chars_encode_utf8("."@);
        is_ascii_chars_encode_utf8(".."@);
        assert("~".spec_bytes() =~= seq![126u8]);
        assert("".spec_bytes().len() == 0);
        assert(".".spec_bytes() =~= seq![46u8]);
        assert("..".spec_bytes() =~= seq![46u8, 46u8]);
    }
    let unreserved = opaque_path_segment("~");
    let empty = opaque_path_segment("");
    let current = opaque_path_segment(".");
    let parent = opaque_path_segment("..");
    let ghost bytes = value.spec_bytes();
    let ghost disallowed = exists |i: int| 0 <= i < bytes.len() && {
        let b = #[trigger] bytes[i];
        !(b == 45 || b == 46 || b == 95 || b == 126
            || (48 <= b && b < 58) || (65 <= b && b < 91) || (97 <= b && b < 123))
    };
    let ghost navigation = bytes =~= seq![46u8] || bytes =~= seq![46u8, 46u8];
    assert(accepted == (bytes.len() > 0 && !navigation && !disallowed) && unreserved && !empty && !current && !parent); // checks redirect_segment_rule with check_redirect_segment in redirect_segments_are_nonempty_opaque_names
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
    let writer = worker_permissions_allow(true, true, true, true);
    let reader = worker_permissions_allow(true, false, true, true);
    assert(writer && !reader && !allowed == (!bindings || !records || (audit && !write))); // checks worker_permission_rule with check_worker_permissions in worker_requires_both_capabilities_and_audit_write_requires_its_permission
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
    let first_record = SubjectFencing {
        incarnation_has_text: true,
        revision: 1,
        token_generation: 1,
        refresh_lease: None,
    };
    let impossible_generation = SubjectFencing {
        token_generation: 2,
        ..first_record
    };
    let valid = first_record.validate();
    let refused = impossible_generation.validate();
    let ghost malformed = match &refused {
        Err(StoreError::Malformed(detail)) => detail@ == "subject auth fencing is invalid"@,
        _ => false,
    };
    assert(expected && valid is Ok && malformed); // checks subject_fencing_rule with check_subject_fencing in stored_subject_requires_ordered_counters_and_refresh_custody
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


pub fn check_permission_grants(capability: Capability) {
    let personal = grants_for_permission("*");
    let product = grants_for_permission("cma:*");
    let unknown = grants_for_permission("cma:unknown");
    let ghost own_work = matches!(capability, Capability::CreateSandbox | Capability::UseOwnSandboxes
        | Capability::DeleteOwnSandbox | Capability::ManageOwnProfiles | Capability::ManageOwnBots
        | Capability::PublishTriggers | Capability::LaunchTriggers);
    let ghost personal_scope = personal@.contains(capability) == own_work;
    let ghost product_scope = product@.contains(capability) == !(capability is UseBindingConversations);
    assert(!personal@.contains(Capability::ConfigurePlatform) && personal_scope && product_scope && !unknown@.contains(capability)); // checks permission_grants_rule with check_permission_grants in provider_wildcards_grant_only_their_literal_sets
    assert(personal@.contains(Capability::UseOwnSandboxes));
    assert(product@.contains(Capability::ConfigurePlatform));
    assert(!product@.contains(Capability::UseBindingConversations));
}

pub fn check_permission_append(grants: &mut Vec<Capability>, capability: Capability) {
    let ghost original = grants@;
    append_permission_grants(grants, "cma:admin:sandboxes");
    assert(grants@.take(original.len() as int) =~= original);
    let ghost added = grants@.skip(original.len() as int);
    let ghost sandbox_reader = capability is ReadAllSandboxes || capability is ReadRuntimeInventory;
    assert(added.contains(Capability::ReadRuntimeInventory) && added.contains(capability) == sandbox_reader); // checks permission_append_rule with check_permission_append in provider_wildcards_grant_only_their_literal_sets
    assert(added.contains(Capability::ReadAllSandboxes));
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

pub fn check_ambient_claims(claims: &JwtClaims) {
    let allowed = claims.permits_ambient();
    let relay = JwtClaims { token_type: TokenType::Access, restricted: 128 };
    let refused = relay.permits_ambient();
    let later_flag = JwtClaims { token_type: TokenType::Other, restricted: 256 };
    let permitted = later_flag.permits_ambient();
    assert(!refused && permitted && (allowed ==> !(claims.token_type is RestrictedAmbient) && claims.restricted % 256 == 0)); // checks ambient_claims_rule with check_ambient_claims in jwt_claim_authority_has_distinct_restriction_classes
}

pub fn check_personal_claims(claims: &JwtClaims) {
    let allowed = claims.permits_personal();
    let actor = JwtClaims { token_type: TokenType::Access, restricted: 1024 };
    let refused = actor.permits_personal();
    let later_flag = JwtClaims { token_type: TokenType::Other, restricted: 2048 };
    let permitted = later_flag.permits_personal();
    assert(!refused && permitted && (allowed ==> claims.restricted % 2048 == 0)); // checks personal_claims_rule with check_personal_claims in jwt_claim_authority_has_distinct_restriction_classes
}

pub fn check_command_claims(claims: &JwtClaims) {
    let allowed = claims.permits_independent_commands();
    let forwarded = JwtClaims { token_type: TokenType::Access, restricted: 524288 };
    let refused = forwarded.permits_independent_commands();
    let access = JwtClaims { token_type: TokenType::Access, restricted: 0 };
    let permitted = access.permits_independent_commands();
    assert(!refused && permitted && (allowed ==> claims.token_type is Access)); // checks command_claims_rule with check_command_claims in jwt_claim_authority_has_distinct_restriction_classes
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
    let zeros = [0u8; 32];
    let ones = [1u8; 32];
    let exact = custody_identity_matches(&zeros, &zeros);
    let different = custody_identity_matches(&zeros, &ones);
    assert(zeros@[0] == 0);
    assert(ones@[0] == 1);
    assert(matches == (a@ =~= b@) && exact && !different); // checks custody_identity_rule with check_custody_identity in proxy_grants_validate_stored_field_bounds_and_identity
}

pub fn check_invalid_bearer() {
    let error = invalid_bearer();
    assert(match error { StoreError::Malformed(detail) => detail@ =~= "API bearer custody identity is invalid"@, _ => false }); // checks malformed_bearer with check_invalid_bearer in bearer_custody_accepts_only_representable_whole_second_expiry
}

pub fn check_actor_grant(authority: &ActorAuthority) {
    let grant = authority.grant();
    let subject = SubjectId("owner".to_string());
    let browser_link = ActorAuthority {
        active: true,
        revoked: false,
        link_id: "actor-link",
        subject: Some(&subject),
        incarnation: Some("incarnation"),
        activation: &ActorActivation::BrowserConsent,
    };
    let revoked_link = ActorAuthority { revoked: true, ..browser_link };
    let browser_grant = browser_link.grant();
    let revoked_grant = revoked_link.grant();
    let ghost browser_scope = browser_grant is Some && browser_grant->Some_0.scope is OrdinaryCma;
    assert((authority.revoked ==> grant.is_none()) && revoked_grant.is_none() && browser_scope); // checks actor_grant_rule with check_actor_grant in active_actor_grants_preserve_identity_and_scope
    assert(grant is Some && authority.activation is BrowserConsent ==> grant->Some_0.scope is OrdinaryCma);
}

pub fn check_owned_actor_grant(fields: &GrantFields) {
    let grant = fields.to_owned_grant();
    assert(grant.credential_incarnation@ =~= fields.incarnation@); // checks owned_actor_grant_rule with check_owned_actor_grant in active_actor_grants_preserve_identity_and_scope
    assert(grant.grant_id@ =~= fields.link_id@);
    assert(grant.subject.0@ =~= fields.subject.0@);
    assert(grant.scope == fields.scope);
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

pub fn check_standing_gate(owner: bool) {
    let refusal = standing_gate("GET", "/api/v1/account/deletion", false);
    let allow = standing_gate("POST", "/api/v1/account/deletion", true);
    let deletion = standing_gate("POST", "/api/v1/account/deletion", owner);
    assert(refusal is RequiresOwnerSession && allow is Allow && ((deletion is Allow) == owner)); // checks standing_gate_rule with check_standing_gate in account_erasure_routes_and_entitlements_require_the_correct_authority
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


pub fn check_command_routes(method: &str, path: Option<&str>) {
    let response_admitted = is_response_command_route(method, path);
    let response = is_response_command_route("POST", Some("/api/v2/responses"));
    let response_read = is_response_command_route("GET", Some("/api/v2/responses"));
    assert(response && !response_read && (response_admitted ==> method@ =~= "POST"@ && path is Some)); // checks response_command_route with check_command_routes in post_auth_deferral_requires_exact_route_and_unbound_authority
    let direct_admitted = is_agent_command_admission_route(method, path);
    let direct = is_agent_command_admission_route("POST", Some("/api/v1/agents/{id}/input"));
    let direct_read = is_agent_command_admission_route("GET", Some("/api/v1/agents/{id}/input"));
    assert(direct && !direct_read && (direct_admitted ==> method@ =~= "POST"@ && path is Some)); // checks agent_command_route with check_command_routes in post_auth_deferral_requires_exact_route_and_unbound_authority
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

mod sign_in_boundary_client;
mod login_callback_code_client;
mod owner_link_request_client;

include!("standing_selection_client.rs");

mod bearer_admission_client;

mod bot_key_owner_client;

mod local_key_name_client;

mod relay_client;

mod worker_boundary_client;
mod retained_identity_client;
mod creation_refusal_client;
mod bearer_projection_client;
mod return_target_client;
