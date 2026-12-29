use cma_api_rest::{
    entity_tag_closes, entity_tag_equal, entity_tag_wildcard, idempotency_header, key_allowed, operator_key_valid, page_limit,
    parse_entity_tag, parse_entity_tag_list, require_idempotency_key, revalidate, trim_ows_end, trim_ows_start, HttpProblem, IdempotencyProblem,
};
use vstd::prelude::*;

use cma_api_rest::{
    desktop_origin_allowed, guild_share_person_allowed, live_event_allowed,
    owner_session_authority, profile_reader_allowed, profile_revision_visible,
};

use cma_api_rest::{embed_identifier_valid, lower_hex_bytes, read_idempotent_body};

verus! {

pub fn check_entity_tag(input: &[u8]) {
    let result = parse_entity_tag(input);
    let ghost bytes = input@;
    let ghost start = if bytes.len() >= 2 && bytes[0] == b'W' && bytes[1] == b'/' {
        2int
    } else {
        0int
    };
    let ghost expected = start < bytes.len() && bytes[start] == b'"'
        && (exists|end: int| start < end < bytes.len() && #[trigger] bytes[end] == b'"'
            && (forall|i: int| start < i < end ==>
                (b'!' == #[trigger] bytes[i] || b'#' <= bytes[i] <= b'~' || 0x80 <= bytes[i])));
    assert(result.is_some() == expected); // checks entity_tag_rule with check_entity_tag in entity_tag_returns_the_exact_quoted_tag_and_suffix

    if let Some((tag, rest)) = result {
        let ghost boundary = start + tag@.len();
        assert(start + 2 <= boundary <= bytes.len());
        assert(tag@ == bytes.subrange(start, boundary));
        assert(rest@ == bytes.subrange(boundary, bytes.len() as int));
        assert(tag@[0] == b'"' && tag@[(tag@.len() - 1) as int] == b'"');
        assert(forall|i: int| start < i < boundary - 1 ==> #[trigger] bytes[i] != b'"');
    }
}

pub proof fn entity_tag_literal_boundaries() {
    let empty = seq![34u8, 34];
    assert(entity_tag_closes(empty, 0, 1));
    assert(!entity_tag_closes(empty, 0, 0));
    let weak = seq![87u8, 47, 34, 33, 35, 126, 128, 255, 34, 0];
    assert(weak[2] == 34 && weak[8] == 34 && weak.len() == 10);
    assert forall|i: int| 2 < i < 8 implies
        (#[trigger] weak[i] == 33 || 35 <= weak[i] <= 126 || 128 <= weak[i]) by {
        assert(weak[3] == 33 && weak[4] == 35 && weak[5] == 126);
        assert(weak[6] == 128 && weak[7] == 255);
    }
    assert(entity_tag_closes(weak, 2, 8));
    let space = seq![34u8, 32, 34];
    let del = seq![34u8, 127, 34];
    assert(space[1] == 32 && del[1] == 127);
    assert(!entity_tag_closes(space, 0, 2));
    assert(!entity_tag_closes(del, 0, 2));
    assert(!entity_tag_closes(seq![34u8, 33], 0, 2));
    assert(!entity_tag_closes(seq![34u8, 34, 34], 0, 2));
}


pub fn check_page_limit() {
    let default = page_limit(None, 50);
    let override_limit = page_limit(Some(200), 50);
    let zero = page_limit(Some(0), 50);
    assert(default == 50 && override_limit == 200 && zero == 0); // checks page_limit_rule with check_page_limit in resource_page_preserves_default_bounds_and_refusal_order
}

pub fn check_revalidation() {
    let malformed_match = revalidate(true, true);
    let clean_match = revalidate(false, true);
    let clean_nonmatch = revalidate(false, false);
    assert(!malformed_match && clean_match && !clean_nonmatch); // checks revalidation_rule with check_revalidation in entity_tag_precondition_preserves_validator_precedence
}

pub fn check_covered_key() {
    let ordinary = key_allowed(false, false, false, true, false);
    let correct = key_allowed(true, true, true, false, true);
    let with_query = key_allowed(true, true, true, true, true);
    let unsupported = key_allowed(true, true, true, false, false);
    assert(ordinary && correct && !with_query && !unsupported); // checks covered_key_rule with check_covered_key in operation_key_headers_preserve_wire_refusals
}

pub fn check_operator_key(input: &[u8]) {
    let accepted = operator_key_valid(input);
    let ghost expected = 1 <= input.len() <= 128
        && forall|i: int| 0 <= i < input.len() ==> 0x21 <= #[trigger] input@[i] <= 0x7e;
    assert(accepted == expected); // checks operator_key_rule with check_operator_key in operator_idempotency_key_retains_its_distinct_limit
}

pub fn check_key_problem() {
    let missing = IdempotencyProblem::Missing.metadata();
    let invalid = IdempotencyProblem::Invalid.metadata();
    let pending = IdempotencyProblem::Pending.metadata();
    let recovery = IdempotencyProblem::RecoveryRequired.metadata();
    let reused = IdempotencyProblem::Reused.metadata();
    let ghost correct = missing.0 == 400 && missing.2 == "missing_idempotency_key"
        && invalid.0 == 400 && invalid.2 == "invalid_idempotency_key"
        && pending.0 == 409 && pending.2 == "idempotency_in_flight"
        && recovery.0 == 409 && recovery.2 == "idempotency_recovery_required"
        && reused.0 == 422 && reused.2 == "idempotency_key_reused";
    assert(correct); // checks key_problem_rule with check_key_problem in operation_key_refusals_render_exact_status_and_problem_code
}

pub fn check_leading_ows(bytes: &[u8]) {
    let result = trim_ows_start(bytes);
    assert(result.len() == 0 || result@[0] != 32 && result@[0] != 9); // checks leading_ows_rule with check_leading_ows in entity_tag_precondition_preserves_validator_precedence
}

pub fn check_trailing_ows(bytes: &[u8]) {
    let result = trim_ows_end(bytes);
    assert(result.len() == 0 || result@[result.len() as int - 1] != 32 && result@[result.len() as int - 1] != 9); // checks trailing_ows_rule with check_trailing_ows in entity_tag_precondition_preserves_validator_precedence
}

pub fn check_wildcard(input: &[u8], single: bool) {
    let actual = entity_tag_wildcard(input, single);
    let ghost bytes = input@;
    let ghost wildcard = exists|i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'*'
        && (forall|j: int| 0 <= j < bytes.len() && j != i ==> {
            let value = #[trigger] bytes[j];
            value == b' ' || value == b'\t'
        });
    proof! {
        if actual {
            let i = choose|i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'*'
                && cma_api_rest::all_ows(bytes.subrange(0, i))
                && cma_api_rest::all_ows(bytes.subrange(i + 1, bytes.len() as int));
            assert forall|j: int| 0 <= j < bytes.len() && j != i
                implies bytes[j] == b' ' || #[trigger] bytes[j] == b'\t' by {
                if j < i {
                    assert(bytes.subrange(0, i)[j] == bytes[j]);
                } else {
                    assert(bytes.subrange(i + 1, bytes.len() as int)[j - i - 1] == bytes[j]);
                }
            }
        }
        if single && wildcard {
            let i = choose|i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'*'
                && (forall|j: int| 0 <= j < bytes.len() && j != i ==>
                    #[trigger] bytes[j] == b' ' || bytes[j] == b'\t');
            assert forall|j: int| 0 <= j < i implies cma_api_rest::ows(#[trigger] bytes.subrange(0, i)[j]) by {
                assert(bytes.subrange(0, i)[j] == bytes[j]);
            }
            assert forall|j: int| 0 <= j < bytes.len() - i - 1
                implies cma_api_rest::ows(#[trigger] bytes.subrange(i + 1, bytes.len() as int)[j]) by {
                assert(bytes.subrange(i + 1, bytes.len() as int)[j] == bytes[i + j + 1]);
            }
        }
    }
    assert(actual == (single && wildcard)); // checks wildcard_rule with check_wildcard in entity_tag_precondition_preserves_validator_precedence
}


pub fn check_http_problem() {
    let zero = HttpProblem::RateLimited { retry_after_seconds: 0 }.metadata();
    let upper = HttpProblem::RateLimited { retry_after_seconds: u64::MAX }.metadata();
    let runtime = HttpProblem::RuntimeRequestCapacityExhausted.metadata();
    let missing = HttpProblem::NotFound.metadata();
    let unavailable = HttpProblem::RequestBudgetUnavailable.metadata();
    let ghost correct = zero.0 == 429 && zero.1 == Some(1) && upper.1 == Some(u64::MAX)
        && runtime.1 == Some(1) && runtime.4 == "runtime_request_capacity_exhausted"
        && missing.0 == 404 && missing.1.is_none() && missing.4 == "not_found"
        && unavailable.0 == 503 && unavailable.1.is_none();
    assert(correct); // checks http_problem_rule with check_http_problem in http_refusal_mapping_keeps_retry_bounds_and_wire_metadata
}


pub fn check_tag_equality(a: &[u8], b: &[u8]) {
    let matches = entity_tag_equal(a, b);
    let ghost expected = a.len() == b.len()
        && forall|i: int| 0 <= i < a.len() ==> #[trigger] a@[i] == b@[i];
    proof! {
        if expected {
            vstd::assert_seqs_equal!(a@ == b@);
        }
    }
    assert(matches == expected); // checks tag_equality_rule with check_tag_equality in entity_tag_precondition_preserves_validator_precedence
}

pub fn check_tag_list() {
    let field = [44u8, 32, 87, 47, 34, 88, 44, 89, 34, 44, 9];
    let target = [34u8, 88, 44, 89, 34];
    let actual = parse_entity_tag_list(&field, &target);
    proof! {
        use cma_api_rest::{join_members, member_matches, member_valid,
            valid_validator_members, ValidatorMember};
        let wire = seq![87u8, 47, 34, 88, 44, 89, 34];
        assert forall|i: int| 2 < i < 6 implies 35 <= #[trigger] wire[i] <= 126 by {
            assert(wire[3] == 88 && wire[4] == 44 && wire[5] == 89);
        };
        assert(entity_tag_closes(wire, 2, 6));
        let tag = ValidatorMember::Tag { before: seq![32u8], wire, after: Seq::empty() };
        let members = seq![
            ValidatorMember::Empty(Seq::empty()),
            tag,
            ValidatorMember::Empty(seq![9u8]),
        ];
        assert(member_valid(members[0]));
        assert(member_valid(members[1]));
        assert(member_valid(members[2]));
        reveal_with_fuel(join_members, 3);
        vstd::assert_seqs_equal!(field@ == join_members(members));
        assert(valid_validator_members(field@, members));
        vstd::assert_seqs_equal!(target@ == wire.subrange(2, 7));
        assert(member_matches(members[1], target@));
    }
    assert(actual == Some(true)); // checks list_match_rule with check_tag_list in entity_tag_precondition_preserves_validator_precedence
}


pub fn check_idempotency_fields(bytes: &[u8]) {
    let absent = idempotency_header(None, false);
    let one = idempotency_header(Some(bytes), false);
    let repeated = idempotency_header(Some(bytes), true);
    assert(absent is Ok && absent->Ok_0.is_none() && one is Ok && one->Ok_0 == Some(bytes) && repeated is Err && repeated->Err_0 is Invalid); // checks idempotency_fields_rule with check_idempotency_fields in operation_key_headers_preserve_wire_refusals
}

pub fn check_required_key(bytes: &[u8]) {
    let absent = require_idempotency_key::<&[u8]>(None);
    let present = require_idempotency_key(Some(bytes));
    assert(absent is Err && absent->Err_0 is Missing && present is Ok && present->Ok_0 == bytes); // checks required_key_rule with check_required_key in operation_key_headers_preserve_wire_refusals
}


pub fn check_live_audience() {
    let shared_thought = live_event_allowed(true, false);
    let owner_thought = live_event_allowed(true, true);
    let shared_normal = live_event_allowed(false, false);
    assert(!shared_thought && owner_thought && shared_normal); // checks live_audience_rule with check_live_audience in authorization_helpers_preserve_projection_rules
}

pub fn check_desktop_origin() {
    let cookie_without_origin = desktop_origin_allowed(0, false, true);
    let bearer_without_origin = desktop_origin_allowed(0, false, false);
    let duplicate = desktop_origin_allowed(2, true, false);
    let allowed = desktop_origin_allowed(1, true, true);
    assert(!cookie_without_origin && bearer_without_origin && !duplicate && allowed); // checks desktop_origin_rule with check_desktop_origin in authorization_helpers_preserve_projection_rules
}

pub fn check_profile_reader() {
    let manage = profile_reader_allowed(true, false);
    let use_sandbox = profile_reader_allowed(false, true);
    let neither = profile_reader_allowed(false, false);
    assert(manage && use_sandbox && !neither); // checks profile_reader_rule with check_profile_reader in authorization_helpers_preserve_projection_rules
}

pub fn check_profile_visibility() {
    let owner_retired = profile_revision_visible(true, false, false, true);
    let public_active = profile_revision_visible(false, true, true, false);
    let public_retired = profile_revision_visible(false, true, true, true);
    let private = profile_revision_visible(false, true, false, false);
    assert(owner_retired && public_active && !public_retired && !private); // checks profile_visibility_rule with check_profile_visibility in authorization_helpers_preserve_projection_rules
}

pub fn check_owner_session() {
    let bearer = owner_session_authority(true, Some(17u32));
    let owner = owner_session_authority(false, Some(17u32));
    let absent = owner_session_authority::<u32>(false, None);
    assert(bearer.is_none() && owner == Some(17) && absent.is_none()); // checks owner_session_rule with check_owner_session in authorization_helpers_preserve_projection_rules
}

pub fn check_guild_share_person() {
    let session = guild_share_person_allowed(true, false, true, false);
    let signed = guild_share_person_allowed(true, false, false, true);
    let other_auth = guild_share_person_allowed(true, true, true, true);
    let missing_authority = guild_share_person_allowed(true, false, false, false);
    let extractor_owns_absence = guild_share_person_allowed(false, false, false, false);
    assert(session && signed && !other_auth && !missing_authority && extractor_owns_absence); // checks guild_share_person_rule with check_guild_share_person in authorization_helpers_preserve_projection_rules
}


pub fn check_lower_hex(bytes: &[u8], length: usize) {
    let actual = lower_hex_bytes(bytes, length);
    let ghost expected = bytes.len() == length && forall|i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes@[i];
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    };
    assert(actual == expected); // checks lower_hex_rule with check_lower_hex in rest_text_and_body_rules_preserve_parser_limits
}

pub fn check_keyed_body() {
    let keyed_refusal = read_idempotent_body(false, true);
    let unkeyed_refusal = read_idempotent_body(false, false);
    let json = read_idempotent_body(true, false);
    assert(keyed_refusal && !unkeyed_refusal && json); // checks body_read_rule with check_keyed_body in rest_text_and_body_rules_preserve_parser_limits
}

pub fn check_embed_identifier(bytes: &[u8]) {
    let actual = embed_identifier_valid(bytes);
    let ghost expected = 1 <= bytes.len() <= 128
        && forall|i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes@[i];
            b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || byte == b'_' || byte == b'-'
        };
    assert(actual == expected); // checks embed_identifier_rule with check_embed_identifier in rest_text_and_body_rules_preserve_parser_limits
}

}
