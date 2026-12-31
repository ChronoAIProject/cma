use cma_api_rest::{request_activity_plan, ticket_redeemable, OutcomeCodeEdit, RequestActivity, RequestActivityPlan};
use cma_api_rest::{
    entity_tag_closes, entity_tag_equal, entity_tag_wildcard, idempotency_header, key_allowed, operator_key_valid, page_limit,
    parse_entity_tag, parse_entity_tag_list, require_idempotency_key, revalidate, trim_ows_end, trim_ows_start, HttpProblem, IdempotencyProblem,
};
use vstd::prelude::*;

mod agent_access_approval_client;
mod agent_admission_client;
mod agent_artifact_client;
mod agent_share_link_client;
mod answer_deliverable_client;
mod attachment_upload_client;
mod browser_diagnostics_client;
mod guild_permission_client;
mod http_observation_client;
mod idempotency_guard_client;
mod image_manager_retirement_client;
mod openapi_cache_client;
mod sandbox_usage_client;
mod trigger_publish_client;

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

    let quoted = parse_entity_tag(&[b'"', b'"', b't', b'a', b'i', b'l']);
    let unterminated = parse_entity_tag(&[b'W', b'/', b'"', b'x']);
    assert(quoted.is_some() && quoted.unwrap().0@ == seq![b'"', b'"']);
    assert(quoted.unwrap().1@ == seq![b't', b'a', b'i', b'l'] && unterminated.is_none());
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


pub fn check_page_limit(requested: Option<u16>, fallback: u16) {
    let default = page_limit(None, 50);
    let override_limit = page_limit(Some(200), 50);
    let zero = page_limit(Some(0), 50);
    assert(default == 50 && override_limit == 200 && zero == 0); // checks page_limit_rule with check_page_limit in resource_page_preserves_default_bounds_and_refusal_order
    let chosen = page_limit(requested, fallback);
    assert(chosen == match requested { Some(n) => n, None => fallback });
}

pub fn check_revalidation(malformed: bool, matched: bool) {
    let malformed_match = revalidate(true, true);
    let clean_match = revalidate(false, true);
    let clean_nonmatch = revalidate(false, false);
    assert(!malformed_match && clean_match && !clean_nonmatch); // checks revalidation_rule with check_revalidation in entity_tag_precondition_preserves_validator_precedence
    let result = revalidate(malformed, matched);
    assert(result <==> matched && !malformed);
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

    let visible = operator_key_valid(&[b'~']);
    let space = operator_key_valid(&[b' ']);
    assert(visible && !space);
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

    let blank = trim_ows_start(&[b' ']);
    let input: &[u8] = &[b'X'];
    let literal = trim_ows_start(input);
    assert(blank.len() == 0);
    assert(literal@ =~= seq![b'X']) by {
        let removed = input@.len() - literal@.len();
        if removed > 0 {
            let prefix = input@.subrange(0, removed);
            assert(prefix[0] == b'X');
            assert(prefix[0] == 32 || prefix[0] == 9);
            assert(false);
        }
    }
}

pub fn check_trailing_ows(bytes: &[u8]) {
    let result = trim_ows_end(bytes);
    assert(result.len() == 0 || result@[result.len() as int - 1] != 32 && result@[result.len() as int - 1] != 9); // checks trailing_ows_rule with check_trailing_ows in entity_tag_precondition_preserves_validator_precedence

    let blank = trim_ows_end(&[b' ']);
    let input: &[u8] = &[b'X'];
    let literal = trim_ows_end(input);
    assert(blank.len() == 0);
    assert(literal@ =~= seq![b'X']) by {
        if literal@.len() == 0 {
            let suffix = input@.subrange(0, input@.len() as int);
            assert(suffix[0] == b'X');
            assert(suffix[0] == 32 || suffix[0] == 9);
            assert(false);
        }
    }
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

    let single_star = entity_tag_wildcard(&[b'*'], true);
    let repeated_star = entity_tag_wildcard(&[b'*'], false);
    assert(single_star && !repeated_star);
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

    let equal = entity_tag_equal(&[b't', b'a', b'g'], &[b't', b'a', b'g']);
    let different = entity_tag_equal(&[b't', b'a', b'g'], &[b'T', b'A', b'G']);
    assert(equal && !different);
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

pub fn check_profile_reader(manage: bool, use_sandboxes: bool) {
    let manage_only = profile_reader_allowed(true, false);
    let use_sandbox = profile_reader_allowed(false, true);
    let neither = profile_reader_allowed(false, false);
    assert(manage_only && use_sandbox && !neither); // checks profile_reader_rule with check_profile_reader in authorization_helpers_preserve_projection_rules
    let result = profile_reader_allowed(manage, use_sandboxes);
    assert(!result <==> !manage && !use_sandboxes);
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

    let lower = lower_hex_bytes(&[b'0', b'a'], 2);
    let upper = lower_hex_bytes(&[b'0', b'A'], 2);
    assert(lower && !upper);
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

    let path_free = embed_identifier_valid(&[b'X', b'_', b'1']);
    let path = embed_identifier_valid(&[b'x', b'/', b'y']);
    assert(path_free && !path);
}


pub fn check_activity_actor(actual: &str, expected: &str)
    requires actual@ != expected@
{
    let decision = request_activity_plan(RequestActivity {
        actor: Some(actual),
        expected_actor: Some(expected),
        method: None,
        route: None,
        channel: None,
        status: None,
        outcome_code: None,
        unconfirmed_code: "outcome_unconfirmed",
    });
    assert(decision is RefuseActor); // checks request_activity_rule with check_activity_actor in activity_request_plan_preserves_refusal_order_and_public_fields
}

pub fn check_activity_projection(route: &[u8], code: &str)
    requires code@ != "outcome_unconfirmed"@
{
    let decision = request_activity_plan(RequestActivity {
        actor: Some("owner"),
        expected_actor: Some("owner"),
        method: Some("POST"),
        route: Some(route),
        channel: Some("service"),
        status: Some(599),
        outcome_code: Some(code),
        unconfirmed_code: "outcome_unconfirmed",
    });
    assert(decision is ScrubAndPublish);
    let RequestActivityPlan::ScrubAndPublish { keep_route, keep_channel, status, outcome } = decision else {
        return;
    };
    assert(keep_channel && status == Some(599) && outcome == OutcomeCodeEdit::Status(599));
    assert(keep_route == (route.len() > 0 && route@[0] == b'/' // checks route_template_rule with check_activity_projection in activity_request_plan_preserves_refusal_order_and_public_fields
        && forall|i: int| 0 <= i < route.len() ==> {
            let byte = #[trigger] route@[i];
            b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
                || byte == b'{' || byte == b'}' || byte == b'*' || byte == b'.'
                || byte == b'-' || byte == b'_' || byte == b'/'
        }));
}

pub fn check_ticket_resource(expires_after_now: bool, stored: &str, requested: &str) {
    let allowed = ticket_redeemable(expires_after_now, stored, requested);
    assert(allowed == (expires_after_now && stored@ == requested@)); // checks ticket_resource_rule with check_ticket_resource in attachment_ticket_is_consumed_on_resource_refusal

    let matched = ticket_redeemable(true, "sandbox-a", "sandbox-a");
    let expired = ticket_redeemable(false, "sandbox-a", "sandbox-a");
    assert(matched && !expired);
}


pub fn check_ticket_payload(expires: bool, stored: &str, target: &str) {
    let payload = cma_api_rest::ticket_payload(expires, stored, target, 1u8, 2u8, 3u8);
    assert(payload.is_some() == (expires && stored@ == target@));
    assert(payload.is_some() ==> payload == Some((1u8, 2u8, 3u8))); // checks ticket_payload_rule with check_ticket_payload in attachment_ticket_is_consumed_on_resource_refusal
}

pub fn ticket_time_boundary(remaining: Option<u128>) {
    use cma_api_rest::ticket_remaining_live;
    let expired = ticket_remaining_live(None);
    let equal = ticket_remaining_live(Some(0));
    let live = ticket_remaining_live(Some(1));
    assert(!expired && !equal && live); // checks ticket_remaining_live_rule with ticket_time_boundary in attachment_ticket_store_outcomes_preserve_custody_and_expiry
    let result = ticket_remaining_live(remaining);
    assert(result == (remaining.is_some() && remaining.unwrap() != 0));
}

pub fn taken_ticket_preserves_store_and_payload(
    taken: Result<Option<cma_api_rest::TakenAttachmentTicket<u8, u16, u32>>, u64>,
    requested: &str,
) {
    use cma_api_rest::{redeem_taken_attachment_ticket, TakenAttachmentTicket};
    let accepted = redeem_taken_attachment_ticket(
        Ok::<_, u64>(Some(TakenAttachmentTicket {
            remaining_ns: Some(1), resource: "sandbox-a".to_string(), payload: (2u8, 3u16, 4u32),
        })), "sandbox-a",
    );
    let wrong_resource = redeem_taken_attachment_ticket(
        Ok::<_, u64>(Some(TakenAttachmentTicket {
            remaining_ns: Some(1), resource: "sandbox-a".to_string(), payload: (2u8, 3u16, 4u32),
        })), "sandbox-b",
    );
    let refused = redeem_taken_attachment_ticket::<u8, u16, u32, _>(Err(9u64), "sandbox-a");
    let absent = redeem_taken_attachment_ticket::<u8, u16, u32, u64>(Ok(None), "sandbox-a");
    assert(accepted == Ok(Some((2u8, 3u16, 4u32))) && wrong_resource == Ok(None) && refused == Err(9u64) && absent == Ok(None)); // checks taken_attachment_ticket_rule with taken_ticket_preserves_store_and_payload in attachment_ticket_store_outcomes_preserve_custody_and_expiry
    let ghost original = taken;
    let result = redeem_taken_attachment_ticket(taken, requested);
    proof {
        match original {
            Err(error) => assert(result == Err(error)),
            Ok(None) => assert(result == Ok(None)),
            Ok(Some(ticket)) => {
                let ghost usable = ticket.remaining_ns.is_some() && ticket.remaining_ns.unwrap() > 0
                    && ticket.resource@ == requested@;
                assert(result == Ok(if usable { Some(ticket.payload) } else { None }));
            }
        }
    }
}

pub fn check_upload_charge() {
    use cma_api_rest::transfer_charge::transfer_units;
    let unknown = transfer_units(None, 1_000);
    let floor = transfer_units(Some(20), 1_000);
    let above_floor = transfer_units(Some(21), 1_000);
    let partial = transfer_units(Some(501), 1_000);
    let clamped = transfer_units(Some(1_001), 1_000);
    assert(unknown == 200 && floor == 4 && above_floor == 5 && partial == 101 && clamped == 200); // checks transfer_units_rule with check_upload_charge in upload_charge_keeps_the_floor_exact_rounding_and_full_body_bound
}


pub fn check_entry_intent(deliberate: bool, mandatory: bool) {
    let accepted = cma_api_rest::issue_entry_intent(true, false);
    let review = cma_api_rest::issue_entry_intent(true, true);
    assert(accepted && !review); // checks entry_intent_rule with check_entry_intent in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    let issued = cma_api_rest::issue_entry_intent(deliberate, mandatory);
    assert(issued <==> deliberate && !mandatory);
}

pub fn check_entry_age(now: u64, timestamp: u64) {
    let edge = cma_api_rest::entry_intent_fresh(1000, 400);
    let old = cma_api_rest::entry_intent_fresh(1000, 399);
    let future = cma_api_rest::entry_intent_fresh(1000, 1001);
    assert(edge && !old && !future); // checks entry_age_rule with check_entry_age in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    let fresh = cma_api_rest::entry_intent_fresh(now, timestamp);
    assert(fresh <==> timestamp <= now && now as int - timestamp as int <= 600);
}

pub fn check_entry_cookie() {
    let secure = cma_api_rest::entry_cookie_attributes(true, true);
    let expire = cma_api_rest::entry_cookie_attributes(true, false);
    let insecure = cma_api_rest::entry_cookie_attributes(false, true);
    assert(secure == ("__Host-", "; Secure", 600u64) // checks entry_cookie_rule with check_entry_cookie in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        && expire == ("__Host-", "; Secure", 0u64)
        && insecure == ("", "", 600u64));
}

pub fn check_transcript_continuation() {
    use cma_api_rest::transcript_continuation;
    let first = transcript_continuation("a", None, (None, None, None), Some(20));
    let resume = transcript_continuation("a", Some("a"), (Some(1), Some(0), Some(5)), Some(20));
    let missing = transcript_continuation("a", Some("a"), (Some(1), Some(0), Some(5)), None);
    assert(first && resume && !missing); // checks transcript_continuation_rule with check_transcript_continuation in request_custody_keeps_refusal_precedence_and_store_results
}

pub fn check_worker_lookup() {
    use cma_api_rest::worker_lookup_answer;
    let known = worker_lookup_answer::<(), ()>(Ok(Ok(true)));
    let unknown = worker_lookup_answer::<(), ()>(Ok(Ok(false)));
    let failed = worker_lookup_answer::<(), ()>(Ok(Err(())));
    let expired = worker_lookup_answer::<(), ()>(Err(()));
    assert(known == Some(true) && unknown == Some(false) && failed.is_none() && expired.is_none()); // checks worker_lookup_rule with check_worker_lookup in request_custody_keeps_refusal_precedence_and_store_results
}

pub fn check_launch_subject(subject: &str, authenticated: &str)
    requires subject@.len() > 0, subject@ != authenticated@,
{
    let valid = cma_api_rest::verify_launch_subject(subject, subject, true);
    let mismatch = cma_api_rest::verify_launch_subject(subject, authenticated, true);
    let invalid = cma_api_rest::verify_launch_subject(subject, authenticated, false);
    assert(valid is Ok // checks launch_subject_rule with check_launch_subject in request_custody_keeps_refusal_precedence_and_store_results
        && mismatch == Err(cma_api_rest::ExpectedSubjectError::Mismatch)
        && invalid == Err(cma_api_rest::ExpectedSubjectError::Invalid));
}

pub fn check_creation_binding() {
    let valid = cma_api_rest::creation_binding_valid(true, "same", "same");
    let alternate = cma_api_rest::creation_binding_valid(false, "same", "same");
    assert(valid && !alternate); // checks creation_binding_rule with check_creation_binding in request_custody_keeps_refusal_precedence_and_store_results
}


pub fn check_creation_day(day: &[u8]) {
    use cma_api_rest::creation_key::{decimal_day_value, parse_creation_day};
    let parsed = parse_creation_day(day);
    if let Some(number) = parsed {
        assert(number as int == decimal_day_value(day@)); // checks canonical_day_rule with check_creation_day in covered_creation_keys_require_exact_parts_and_canonical_days
    }

    let zero: &[u8] = &[b'0'];
    let canonical = parse_creation_day(zero);
    let leading_zero = parse_creation_day(&[b'0', b'0']);
    assert(zero@ =~= seq![b'0']);
    reveal_with_fuel(decimal_day_value, 3);
    assert(decimal_day_value(zero@) == 0);
    assert(canonical == Some(0u32) && leading_zero.is_none());
}

pub fn check_creation_key(key: &[u8]) {
    use cma_api_rest::creation_key::parse_creation_key;
    let fields = parse_creation_key(key);
    if let Some(fields) = fields {
        assert(fields.epoch@ == key@.subrange(5, 37) // checks creation_key_rule with check_creation_key in covered_creation_keys_require_exact_parts_and_canonical_days
            && fields.binding@ == key@.subrange(key.len() as int - 64, key.len() as int));
    }
}

pub fn check_is_covered_creation_key(key: &str) {
    use cma_api_rest::creation_key::{is_covered_key, parse_creation_key};
    let accepted = is_covered_key(key);
    let parsed = parse_creation_key(key.as_bytes());
    let empty = is_covered_key("");
    let ghost bytes = vstd::utf8::encode_utf8(key@);
    proof {
        reveal_strlit("");
        reveal_with_fuel(vstd::utf8::encode_utf8, 1);
    }
    assert(!empty && (accepted ==> 137 <= bytes.len() <= 146)); // checks is_covered_creation_key_rule with check_is_covered_creation_key in covered_creation_keys_require_exact_parts_and_canonical_days
    assert(accepted == parsed.is_some());
    assert(accepted ==> bytes.take(5) == seq![b'c', b'm', b'a', b'1', b'.']);
}

pub fn check_creation_lookup(facts: cma_api_rest::creation_key::LookupFacts) {
    use cma_api_rest::creation_key::{lookup_operation, IdentityError, LookupFacts};
    let identity = lookup_operation(facts, &0u8, 0u8, 1u8, 2u8);
    let ghost key_bytes = vstd::utf8::encode_utf8(facts.key@);
    let ghost visible = 1 <= key_bytes.len() <= 255
        && (forall|i: int| 0 <= i < key_bytes.len() ==> b'!' <= #[trigger] key_bytes[i] <= b'~');
    assert(!visible ==> identity == Err(IdentityError::Invalid)); // checks lookup_operation_rule with check_creation_lookup in creation_lookup_refuses_invalid_shape_before_wrong_deployment
    assert(identity == Err(IdentityError::Mismatch) ==> visible && facts.deployment@ != facts.expected_deployment@);
    if let Ok(identity) = identity {
        assert(visible && identity.key == facts.key && identity.wire_digest == facts.wire_digest);
        assert(identity.owner == &0u8 && identity.algorithm == 0 && identity.deployment == facts.deployment);
        assert(facts.path@ == "/api/v1/sandboxes"@ ==> identity.operation == 1);
        assert(facts.path@ == "/api/v1/agents"@ ==> identity.operation == 2);
    }
    let deployment = &[b'a'; 64];
    let elsewhere = &[b'b'; 64];
    let example = LookupFacts {
        version: 1, method: "POST", path: "/api/v1/sandboxes", deployment,
        expected_deployment: deployment, wire_digest: deployment, key: "!", claim_id: None,
        operation_id: None,
    };
    let invalid = lookup_operation(
        LookupFacts { key: "", expected_deployment: elsewhere, ..example },
        &0u8, 0u8, 1u8, 2u8,
    );
    let exact = lookup_operation(example, &0u8, 0u8, 1u8, 2u8);
    proof {
        reveal_strlit("");
        reveal_strlit("!");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("!"@[0] == '!');
        assert("!"@.drop_first() =~= Seq::<char>::empty());
        assert((33u32 & 0x7f) == 33u32) by (bit_vector);
        assert(vstd::utf8::encode_scalar(33) =~= seq![b'!']);
        assert(vstd::utf8::encode_utf8("!"@) =~= seq![b'!']);
        assert(deployment@ =~= Seq::new(64, |i: int| b'a'));
        assert(cma_api_rest::lower_hex_rule(deployment@, 64, true));
    }
    assert(invalid == Err(IdentityError::Invalid));
    assert(exact is Ok && exact->Ok_0.operation == 1 && exact->Ok_0.key == "!");
}


pub fn check_request_id(bytes: &[u8]) {
    let valid = cma_api_rest::canonical_request_id(bytes);
    assert(valid == (bytes.len() == 36 && forall|i: int| 0 <= i < 36 ==> { // checks canonical_request_id_rule with check_request_id in canonical_request_id_preserves_exact_uuid_spelling
        let byte = #[trigger] bytes@[i];
        if i == 8 || i == 13 || i == 18 || i == 23 {
            byte == b'-'
        } else {
            b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
        }
    }));
}

pub fn check_model_lineage(
    before: cma_api_rest::model_lineage::ModelLineage,
    after: cma_api_rest::model_lineage::ModelLineage,
)
    requires before.owner@ != after.owner@,
{
    let result = cma_api_rest::model_lineage::same_model_lineage(before, after, true);
    assert(!result); // checks model_lineage_rule with check_model_lineage in model_lineage_rejects_changed_owner_and_credentials
}


pub fn check_worker_input(digest: &[u8]) {
    use cma_api_rest::{worker_digest_request, WorkerRequestError};
    let absent_authority = worker_digest_request(false, Some(digest));
    let invalid = worker_digest_request(true, None);
    assert(absent_authority == Err(WorkerRequestError::AuthenticationRequired) // checks worker_input_rule with check_worker_input in request_custody_keeps_refusal_precedence_and_store_results
        && invalid == Err(WorkerRequestError::InvalidDigest));
}


pub fn check_reservation(bytes: &[u8]) {
    use cma_api_rest::reservation::{reservation_action, Reservation, ReservationAction};
    let pending = reservation_action(Reservation::<&[u8]>::Pending);
    let fenced = reservation_action(Reservation::<&[u8]>::RecoveryRequired);
    let reused = reservation_action(Reservation::<&[u8]>::FingerprintMismatch);
    let replay = reservation_action(Reservation::Complete(bytes));
    assert(pending == ReservationAction::Fenced(IdempotencyProblem::Pending) // checks reservation_action_rule with check_reservation in idempotency_replay_does_not_reexecute_fenced_operations
        && fenced == ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
        && reused == ReservationAction::Refuse(IdempotencyProblem::Reused)
        && replay == ReservationAction::Replay(bytes));
}


pub fn check_runtime_update(mut facts: cma_api_rest::runtime_update::RuntimeUpdateFacts) {
    use cma_api_rest::runtime_update::{runtime_update_decision, UpdateState};
    facts.followup = true;
    let followup = runtime_update_decision(facts);
    assert(!followup.can_update && followup.state == UpdateState::Queued); // checks runtime_update_rule with check_runtime_update in runtime_update_followup_takes_priority_over_pending_failure
    facts.followup = false;
    facts.pending = true;
    facts.failed = true;
    let failed = runtime_update_decision(facts);
    assert(failed.state == UpdateState::Failed);
}


pub fn check_model_availability(deleted: bool, retiring: bool, live: bool, active: bool, capturing: bool) {
    use cma_api_rest::model_lineage::{model_availability, ModelAvailability};
    let hidden = model_availability(false, true, true, true, false);
    let capture_in_progress = model_availability(false, false, true, true, true);
    let ready_to_probe = model_availability(false, false, true, true, false);
    assert(hidden == ModelAvailability::Hidden && capture_in_progress == ModelAvailability::ReadOnly // checks availability_rule with check_model_availability in model_lineage_rejects_changed_owner_and_credentials
        && ready_to_probe == ModelAvailability::Probe);
    let availability = model_availability(deleted, retiring, live, active, capturing);
    assert((availability is Hidden) <==> deleted || retiring);
    assert((availability is Probe) <==> !deleted && !retiring && live && active && !capturing);
}


pub fn check_subject_header(field: &[u8]) {
    let single = cma_api_rest::subject_header(field, false);
    let repeated = cma_api_rest::subject_header(field, true);
    assert(repeated.is_none());
    if let Some(encoded) = single {
        assert(encoded@ == field@.subrange(3, field.len() as int)); // checks subject_header_rule with check_subject_header in request_custody_keeps_refusal_precedence_and_store_results
    }

    let valid = cma_api_rest::subject_header(&[b'v', b'1', b'.', b'Y', b'Q'], false);
    let repeated = cma_api_rest::subject_header(&[b'v', b'1', b'.', b'Y', b'Q'], true);
    assert(valid.is_some() && valid.unwrap()@ == seq![b'Y', b'Q'] && repeated.is_none());
}


pub fn check_profile_page(limit: Option<u16>, empty_cursor: bool) {
    let default = cma_api_rest::profile_page_limit(None, false);
    let maximum = cma_api_rest::profile_page_limit(Some(200), false);
    let invalid = cma_api_rest::profile_page_limit(Some(201), false);
    let cursor = cma_api_rest::profile_page_limit(None, true);
    assert(default == Some(100) && maximum == Some(200) && invalid.is_none() && cursor.is_none()); // checks profile_page_rule with check_profile_page in resource_page_preserves_default_bounds_and_refusal_order
    let page = cma_api_rest::profile_page_limit(limit, empty_cursor);
    assert(page.is_some() <==> !empty_cursor && (limit.is_none() || 1 <= limit.unwrap() <= 200));
    assert(page.is_some() && limit.is_some() ==> page == limit);
}

pub fn check_public_trigger(id: &[u8]) {
    let accepted = cma_api_rest::public_trigger_id(id);
    assert(accepted ==> id.len() >= 4 && id@[0] == b'p' && id@[1] == b'u' // checks public_trigger_rule with check_public_trigger in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        && id@[2] == b'b' && id@[3] == b'_');

    let public = cma_api_rest::public_trigger_id(&[b'p', b'u', b'b', b'_']);
    let placement = cma_api_rest::public_trigger_id(&[b'p', b'l', b'c', b'_']);
    assert(public && !placement);
}

pub fn check_entry_ids(public_id: &[u8], placement_id: &[u8]) {
    let accepted = cma_api_rest::entry_ids(public_id, placement_id);
    assert(accepted ==> public_id.len() >= 4 && placement_id.len() >= 4 // checks entry_ids_rule with check_entry_ids in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        && public_id@[2] == b'b' && placement_id@[2] == b'c');

    let valid = cma_api_rest::entry_ids(&[b'p', b'u', b'b', b'_'], &[b'p', b'l', b'c', b'_']);
    let wrong = cma_api_rest::entry_ids(&[b'p', b'u', b'b', b'_'], &[b'p', b'u', b'b', b'_']);
    assert(valid && !wrong);
}


pub fn check_update_notice(mut facts: cma_api_rest::runtime_update::UpdateNotice) {
    facts.followup = true;
    let notice = cma_api_rest::runtime_update::update_notice(facts);
    assert(notice == Some("Resuming the retained runtime on its original image before updating.")); // checks update_notice_rule with check_update_notice in runtime_update_followup_takes_priority_over_pending_failure
}

pub fn check_retry_guidance() {
    let retry = cma_api_rest::runtime_update::retry_guidance(true, false, true);
    assert(retry == "Retry the runtime update after reviewing the target image."); // checks retry_guidance_rule with check_retry_guidance in runtime_update_followup_takes_priority_over_pending_failure
}


pub fn check_normalized_id(bytes: &[u8]) {
    let result = cma_api_rest::normalized_request_id(bytes);
    if let Some(id) = result {
        assert(id.len() == 36); // checks normalized_id_rule with check_normalized_id in canonical_request_id_preserves_exact_uuid_spelling
    }
}


pub fn check_prefer(field: &[u8], token: &[u8]) {
    let accepted = cma_api_rest::prefer_field_matches(field, token);
    assert(accepted ==> exists|a: int, b: int| #[trigger] cma_api_rest::preference::member(field@, a, b) // checks prefer_rule with check_prefer in request_preferences_match_exact_public_tokens
        && cma_api_rest::preference::matches_token(field@.subrange(a, b), token@));

    let field: &[u8] = &[b'w'];
    let accepted = cma_api_rest::prefer_field_matches(field, field);
    let extra = cma_api_rest::prefer_field_matches(field, &[b'w', b'-']);
    assert(cma_api_rest::preference::member(field@, 0, 1));
    assert(field@.subrange(0, 1) =~= field@);
    assert(cma_api_rest::preference::trimmed(field@, 0, 1));
    assert(accepted && !extra);
}

pub fn check_validator_fields(fields: &[&[u8]], tag: &[u8]) {
    let result = cma_api_rest::validator_fields(fields, tag);
    assert(fields.len() == 0 ==> !result);
    assert(cma_api_rest::single_wildcard(fields@) ==> result);
    assert(fields.len() > 1 && !cma_api_rest::field_valid(fields@[0]@) ==> !result); // checks validator_fields_rule with check_validator_fields in entity_tag_precondition_preserves_validator_precedence

    let one: [&[u8]; 1] = [&[b'*']];
    let wildcard_match = cma_api_rest::validator_fields(&one, &[b'x']);
    let absent = cma_api_rest::validator_fields(&[], &[b'x']);
    assert(wildcard_match && !absent);
}

pub fn check_cache_response(bytes: &[u8], etag: &[u8]) {
    let empty = cma_api_rest::cache_response(true, bytes, etag);
    let full = cma_api_rest::cache_response(false, bytes, etag);
    assert(empty.status == 304 && empty.body.is_none() && empty.content_type.is_none());
    assert(full.status == 200 && full.body.unwrap()@ == bytes@ && full.content_type == Some("application/json"));
    assert(empty.etag@ == etag@ && full.etag@ == etag@ && full.cache_control == "no-cache"); // checks cache_response_rule with check_cache_response in entity_tag_precondition_preserves_validator_precedence
}

pub fn check_capacity_split(limit: usize, reserved: usize) {
    let slots = cma_api_rest::capacity_split(limit, reserved);
    assert(slots.is_none() == (reserved > limit));
    if let Some((ordinary, kept)) = slots {
        assert(ordinary + kept == limit && kept == reserved); // checks capacity_split_rule with check_capacity_split in capacity_split_preserves_admission_limits
    }

    let full = cma_api_rest::capacity_split(16, 16);
    let excess = cma_api_rest::capacity_split(16, 17);
    assert(full == Some((0usize, 16usize)) && excess.is_none());
}

pub fn check_unpooled_reserve(request: usize, unpooled: usize) {
    let separate = cma_api_rest::unpooled_reserve(request, unpooled);
    assert(separate.is_some() == (unpooled > request));
    assert(separate.is_some() ==> separate.unwrap() == unpooled); // checks unpooled_reserve_rule with check_unpooled_reserve in capacity_split_preserves_admission_limits

    let larger = cma_api_rest::unpooled_reserve(1, 8);
    let tied = cma_api_rest::unpooled_reserve(8, 8);
    assert(larger == Some(8usize) && tied.is_none());
}

pub fn check_request_scrub(mut facts: RequestActivity) {
    let mut context = Some(1u8);
    let mut request_id = Some(2u8);
    let mut actor_scope = Some(3u8);
    let mut credential_kind = Some(4u8);
    facts.actor = Some("owner");
    facts.expected_actor = Some("owner");
    facts.method = None;
    let plan = cma_api_rest::scrub_request_activity(
        facts, &mut context, &mut request_id, &mut actor_scope, &mut credential_kind,
    );
    assert(plan is ScrubAndRefuseMethod);
    assert(context.is_none() && request_id.is_none() && actor_scope.is_none() && credential_kind.is_none()); // checks activity_scrub_rule with check_request_scrub in activity_request_plan_preserves_refusal_order_and_public_fields
}

pub fn check_desktop_header(origins: &[String]) {
    let allowed = cma_api_rest::desktop_header_allowed(1, None, origins, false);
    assert(!allowed); // checks desktop_header_rule with check_desktop_header in authorization_helpers_preserve_projection_rules
}

pub fn check_guild_subject() {
    let a = cma_api_rest::guild_subject_allowed(Some("owner"), false, Some("other"), None);
    let b = cma_api_rest::guild_subject_allowed(Some("owner"), false, Some("other"), Some("owner"));
    assert(!a && b); // checks guild_subject_rule with check_guild_subject in authorization_helpers_preserve_projection_rules
}

pub fn check_revision_reader() {
    let reader = cma_api_rest::revision_reader_allowed("owner", "other", true, true, true);
    let owner = cma_api_rest::revision_reader_allowed("owner", "owner", false, false, true);
    assert(!reader && owner); // checks revision_reader_rule with check_revision_reader in authorization_helpers_preserve_projection_rules
}


pub fn check_creation_period() {
    use cma_api_rest::creation_key::{creation_period, CoveredKey, IdentityError};
    let key = CoveredKey {
        epoch: "epoch",
        day: "12",
        day_number: 12,
        nonce: "nonce",
        binding: "expected",
    };
    let ordinary = creation_period(None, false, "wrong");
    let valid = creation_period(Some(key), true, "expected");
    assert(ordinary == Ok(None));
    assert(valid is Ok && valid->Ok_0.is_some() && valid->Ok_0.unwrap().day == 12); // checks creation_period_rule with check_creation_period in creation_lookup_refuses_invalid_shape_before_wrong_deployment
}


pub fn check_selected_path(path: &str, operations: &[(&str, u8)]) {
    let result = cma_api_rest::selected_path(path, operations);
    assert(result <==> exists|i: int| 0 <= i < operations.len() && (#[trigger] operations@[i]).0@ == path@); // checks selected_path_rule with check_selected_path in focused_openapi_keeps_selected_methods_and_reachable_schemas

    let paths = [("/agents", 1u8)];
    let included = cma_api_rest::selected_path("/agents", &paths);
    let excluded = cma_api_rest::selected_path("/agentsx", &paths);
    assert(included && !excluded);
}

pub fn check_path_item(key: &str, verbs: &[&str], selected: &[&str]) {
    let result = cma_api_rest::keep_path_item(key, verbs, selected);
    assert(!result <==> cma_api_rest::named_method(key@, verbs@) && !cma_api_rest::named_method(key@, selected@)); // checks path_item_rule with check_path_item in focused_openapi_keeps_selected_methods_and_reachable_schemas

    let verbs = ["get", "post"];
    let selected = ["get"];
    let metadata = cma_api_rest::keep_path_item("parameters", &verbs, &selected);
    let removed = cma_api_rest::keep_path_item("post", &verbs, &selected);
    assert(metadata && !removed);
}


pub fn check_worker_answer(lookup: Result<Result<bool, u8>, u8>) {
    use cma_api_rest::{worker_answer, WorkerAnswer};
    let missing = worker_answer::<(), ()>(Ok(Ok(false)));
    let failed = worker_answer::<(), ()>(Ok(Err(())));
    let timeout = worker_answer::<(), ()>(Err(()));
    assert(missing is Unknown);
    assert(failed == WorkerAnswer::Refused {
        status: 503,
        code: "worker_classifier_unavailable",
        detail: "Worker credential classification is temporarily unavailable.",
    });
    assert(timeout == failed); // checks worker_answer_rule with check_worker_answer in request_custody_keeps_refusal_precedence_and_store_results
    let answer = worker_answer(lookup);
    assert((answer is KnownWorker) <==> lookup == Ok(Ok(true)));
    assert((answer is Unknown) <==> lookup == Ok(Ok(false)));
}

pub fn check_worker_refusal() {
    use cma_api_rest::{worker_refusal, WorkerRequestError};
    let absent = worker_refusal(WorkerRequestError::AuthenticationRequired);
    let malformed = worker_refusal(WorkerRequestError::InvalidDigest);
    assert(absent.0 == 401 && malformed.0 == 400); // checks worker_refusal_rule with check_worker_refusal in request_custody_keeps_refusal_precedence_and_store_results
}


pub fn check_launch_problem() {
    use cma_api_rest::{launch_subject_problem, ExpectedSubjectError};
    let invalid = launch_subject_problem(ExpectedSubjectError::Invalid);
    let mismatch = launch_subject_problem(ExpectedSubjectError::Mismatch);
    assert(invalid.0 == 400 && mismatch.0 == 409 && mismatch.3 == "command_subject_mismatch"); // checks launch_problem_rule with check_launch_problem in request_custody_keeps_refusal_precedence_and_store_results
}


pub fn check_activity_fields() {
    let mut route = Some(1u8);
    let mut channel = Some(2u8);
    let mut status = Some(600u16);
    cma_api_rest::publish_activity_fields(&mut route, &mut channel, &mut status, Some(3u8), false, false, None);
    assert(route == Some(3u8) && channel.is_none() && status.is_none()); // checks activity_fields_rule with check_activity_fields in activity_request_plan_preserves_refusal_order_and_public_fields
}


pub fn check_entry_header(value: &[u8]) {
    let accepted = cma_api_rest::single_header(Some(value), true, value);
    assert(!accepted); // checks single_header_rule with check_entry_header in trigger_entry_intent_retains_consent_time_and_cookie_attributes

    let single = cma_api_rest::single_header(Some(&[b'n', b'a', b'v', b'i', b'g', b'a', b't', b'e']), false, &[b'n', b'a', b'v', b'i', b'g', b'a', b't', b'e']);
    let different = cma_api_rest::single_header(Some(&[b'N', b'a', b'v', b'i', b'g', b'a', b't', b'e']), false, &[b'n', b'a', b'v', b'i', b'g', b'a', b't', b'e']);
    assert(single && !different);
}

pub fn check_entry_navigation(navigate: bool, destination: bool, purpose: bool, prefetch: bool) {
    let navigation = cma_api_rest::entry_navigation(true, true, false, false);
    let speculation = cma_api_rest::entry_navigation(true, true, false, true);
    assert(navigation && !speculation); // checks entry_navigation_rule with check_entry_navigation in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    let deliberate = cma_api_rest::entry_navigation(navigate, destination, purpose, prefetch);
    assert(deliberate <==> navigate && destination && !purpose && !prefetch);
}

pub fn check_entry_origin(site: Option<&[u8]>) {
    let accepted = cma_api_rest::entry_origin(true, site);
    assert(accepted <==> site.is_none() || site.unwrap()@ == b"same-origin"@); // checks entry_origin_rule with check_entry_origin in trigger_entry_intent_retains_consent_time_and_cookie_attributes

    let same_origin = cma_api_rest::entry_origin(true, Some(b"same-origin"));
    let bad_origin = cma_api_rest::entry_origin(false, Some(b"same-origin"));
    assert(same_origin && !bad_origin);
}


pub fn check_store_reservation(bytes: Vec<u8>) {
    use cma_types::OperationReservation;
    use cma_api_rest::reservation::{stored_reservation_action, ReservationAction};
    let ghost original = bytes@;
    let pending = stored_reservation_action(OperationReservation::Pending);
    let recovery = stored_reservation_action(OperationReservation::RecoveryRequired);
    let replay = stored_reservation_action(OperationReservation::Complete(bytes));
    assert(pending == ReservationAction::Fenced(IdempotencyProblem::Pending));
    assert(recovery == ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired));
    assert(match replay { ReservationAction::Replay(bytes) => bytes@ == original, _ => false }); // checks stored_reservation_rule with check_store_reservation in idempotency_replay_does_not_reexecute_fenced_operations
}


pub fn check_entry_cookie_value(value: &[u8]) {
    let split = cma_api_rest::entry_cookie_value(value);
    if let Some((timestamp, placement)) = split {
        assert(timestamp@ + seq![b'.'] + placement@ =~= value@); // checks entry_cookie_value_rule with check_entry_cookie_value in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    }

    let pair = cma_api_rest::entry_cookie_value(&[b'1', b'.', b'p', b'l', b'c', b'_', b'a']);
    let missing = cma_api_rest::entry_cookie_value(&[b'1']);
    assert(pair.is_some() && pair.unwrap().0@ == seq![b'1'] && pair.unwrap().1@ == seq![b'p', b'l', b'c', b'_', b'a']);
    assert(missing.is_none());
}


pub fn check_prefer_member() {
    use cma_api_rest::preference::matches_preference;
    let token: &[u8] = &[b' ', b'A', b'\t'];
    let requested: &[u8] = &[b'a'];
    let equal = matches_preference(token, requested);
    let longer = matches_preference(&[b'a', b'-'], requested);
    assert(cma_api_rest::preference::trimmed(token@, 1, 2));
    assert(equal && !longer); // checks prefer_member_rule with check_prefer_member in request_preferences_match_exact_public_tokens
}

pub fn check_prefer_whitespace(byte: u8) {
    use cma_api_rest::preference::is_whitespace;
    let accepted = is_whitespace(byte);
    assert(accepted == (byte == 32 || 9 <= byte <= 13));
    let tab = is_whitespace(9);
    let letter = is_whitespace(b'A');
    assert(tab && !letter); // checks prefer_whitespace_rule with check_prefer_whitespace in request_preferences_match_exact_public_tokens
}

pub fn check_prefer_case(byte: u8) {
    use cma_api_rest::preference::lower;
    let folded = lower(byte);
    assert((byte < b'A' || byte > b'Z') ==> folded == byte);
    let upper = lower(b'Z');
    let other = lower(b'-');
    assert(upper == b'z' && other == b'-'); // checks prefer_case_rule with check_prefer_case in request_preferences_match_exact_public_tokens
}

pub fn check_method_member() {
    let verbs = ["get", "post"];
    let included = cma_api_rest::contains_method("get", &verbs);
    let suffix = cma_api_rest::contains_method("get-extra", &verbs);
    assert(included && !suffix); // checks method_member_rule with check_method_member in focused_openapi_keeps_selected_methods_and_reachable_schemas
}

pub fn check_entry_timestamp(bytes: &[u8]) {
    use cma_api_rest::parse_entry_timestamp;
    use cma_api_rest::creation_key::decimal_day_value;
    use cma_api_rest::entry_timestamp_digits;

    let result = parse_entry_timestamp(bytes);
    if let Some(value) = result {
        assert(value as int == decimal_day_value(entry_timestamp_digits(bytes@))); // checks entry_timestamp_rule with check_entry_timestamp in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        let ghost digits = entry_timestamp_digits(bytes@);
        assert(digits.len() > 0);
        assert(forall|i: int| 0 <= i < digits.len() ==> b'0' <= #[trigger] digits[i] <= b'9');
    }

    let signed: &[u8] = &[b'+', b'0', b'7'];
    let positive = parse_entry_timestamp(signed);
    let negative = parse_entry_timestamp(&[b'-', b'7']);
    let ghost digits = seq![b'0', b'7'];
    assert(entry_timestamp_digits(signed@) =~= digits);
    assert forall|i: int| 0 <= i < digits.len() implies b'0' <= #[trigger] digits[i] <= b'9' by {
        assert(digits[0] == b'0' && digits[1] == b'7');
    }
    reveal_with_fuel(decimal_day_value, 4);
    assert(decimal_day_value(digits) == 7);
    assert(positive == Some(7) && negative.is_none());
}

}

verus! {

pub fn check_account_read_evidence<T>(binding: bool, session: Option<T>, key: Option<T>) {
    use cma_api_rest::account_read_evidence;
    let ghost original_session = session;
    let ghost original_key = key;
    let chosen = account_read_evidence(binding, session, key);
    assert(binding ==> chosen.is_none()); // checks account_read_evidence_rule with check_account_read_evidence in account_reads_apply_binding_veto_and_owner_evidence_precedence
    assert(!binding && original_session.is_some() ==> chosen == original_session);
    assert(!binding && original_session.is_none() ==> chosen == original_key);
    let owner = account_read_evidence(false, Some(3u8), Some(7u8));
    let key = account_read_evidence(false, None, Some(7u8));
    let binding = account_read_evidence(true, Some(3u8), Some(7u8));
    assert(owner == Some(3u8) && key == Some(7u8) && binding.is_none());
}

pub fn check_account_read_subject(caller: &str, reader: Option<&str>) {
    use cma_api_rest::account_read_matches;

    let allowed = account_read_matches(caller, reader);
    assert(allowed <==> reader.is_some() && reader.unwrap()@ == caller@); // checks account_read_subject_rule with check_account_read_subject in account_reads_apply_binding_veto_and_owner_evidence_precedence
    let exact = account_read_matches("owner", Some("owner"));
    let foreign = account_read_matches("owner", Some("foreign"));
    let absent = account_read_matches("owner", None);
    assert(exact && !foreign && !absent);
}

pub fn check_guild_management(
    caller: Option<&str>, binding: bool, session: Option<&str>, signed: Option<&str>,
    key_id: bool, digest: bool,
) {
    use cma_api_rest::guild_management_allowed;
    let allowed = guild_management_allowed(caller, binding, session, signed, key_id, digest);
    assert(caller.is_some() && binding ==> !allowed); // checks guild_management_rule with check_guild_management in personal_key_route_rules_preserve_port_decisions
    assert(caller.is_none() ==> allowed);
    assert(caller.is_some() && !binding ==> (allowed <==>
        key_id && digest || session.is_some() && session.unwrap()@ == caller.unwrap()@
        || signed.is_some() && signed.unwrap()@ == caller.unwrap()@));
    let key = guild_management_allowed(Some("owner"), false, None, None, true, true);
    let proxy = guild_management_allowed(Some("owner"), false, None, None, true, false);
    let foreign = guild_management_allowed(Some("owner"), false, Some("other"), None, false, false);
    let scoped = guild_management_allowed(Some("owner"), true, Some("owner"), None, true, true);
    assert(key && !proxy && !foreign && !scoped);
}

pub fn check_subscription_caller(configured: &str, requested: &str, person: bool, id: Option<&str>, digest: Option<&str>) {
    use cma_api_rest::{subscription_caller_plan, SubscriptionCallerPlan::*};
    let ghost required = configured@ == requested@;
    let plan = subscription_caller_plan(configured, requested, person, id, digest);
    let ghost has_direct_key = required && !person && id.is_some() && digest.is_some()
        && id.unwrap()@.len() > 0 && digest.unwrap()@.len() > 0;
    assert(has_direct_key ==> plan == CheckOutside(id.unwrap(), digest.unwrap())); // checks subscription_caller_rule with check_subscription_caller in personal_key_route_rules_preserve_port_decisions
    assert((plan is Allow) <==> !required || person);
    assert(required && !person && (id.is_none() || digest.is_none()
        || id.unwrap()@.len() == 0 || digest.unwrap()@.len() == 0) ==> plan is Refuse);
    proof {
        reveal_strlit("id");
        reveal_strlit("digest");
        reveal_strlit("");
    }
    let ordinary = subscription_caller_plan("subscription", "ordinary", false, None, None);
    let owner = subscription_caller_plan("subscription", "subscription", true, None, None);
    let key = subscription_caller_plan("subscription", "subscription", false, Some("id"), Some("digest"));
    let empty = subscription_caller_plan("subscription", "subscription", false, Some("id"), Some(""));
    assert(ordinary is Allow && owner is Allow && key == CheckOutside("id", "digest") && empty is Refuse);
}

pub fn check_subscription_attribution<T>(subscription: bool, success: bool, attribution: T) {
    use cma_api_rest::subscription_attribution;
    let ghost selected = attribution;
    let reply = subscription_attribution(subscription, success, attribution);
    assert(reply.is_some() <==> subscription && success); // checks subscription_attribution_rule with check_subscription_attribution in personal_key_route_rules_preserve_port_decisions
    assert(reply.is_some() ==> reply == Some(selected));
    let success = subscription_attribution(true, true, 4u8);
    let failed = subscription_attribution(true, false, 4u8);
    let ordinary = subscription_attribution(false, true, 4u8);
    assert(success == Some(4u8) && failed.is_none() && ordinary.is_none());
}

pub fn check_management_audit<T>(
    safe: bool, success: bool, agent_key: bool, signed: bool, key_id: Option<T>,
) {
    use cma_api_rest::management_audit;
    let ghost original = key_id;
    let plan = management_audit(safe, success, agent_key, signed, key_id);
    assert(!safe && success && agent_key ==> plan == Some(("agent_key", original))); // checks management_audit_rule with check_management_audit in personal_key_route_rules_preserve_port_decisions
    assert(plan.is_some() <==> !safe && success);
    assert(!safe && success && !agent_key ==> plan == Some((if signed { "signed_person" } else { "owner" }, None)));
    let attributed = management_audit(false, true, true, true, Some(7u8));
    let missing = management_audit::<u8>(false, true, true, true, None);
    let safe = management_audit(true, true, true, true, Some(7u8));
    let failed = management_audit(false, false, true, true, Some(7u8));
    assert(attributed == Some(("agent_key", Some(7u8))) && missing == Some(("agent_key", None)));
    assert(safe.is_none() && failed.is_none());
}


pub fn check_required_observation(observed: Option<u8>, refusal: u16) {
    use cma_api_rest::identity_custody::required_observation;
    let selected = required_observation(observed, refusal);
    assert(observed.is_some() ==> selected == Ok(observed.unwrap())); // checks required_observation_rule with check_required_observation in middleware_caller_admission_requires_the_exact_subject
    assert(observed.is_none() ==> selected == Err(refusal));
    let present = required_observation(Some(3u8), 401u16);
    let absent = required_observation(None::<u8>, 401u16);
    assert(present == Ok(3u8) && absent == Err(401u16));
}

pub fn check_middleware_authorization(observed: cma_types::Authorization) {
    use cma_api_rest::identity_custody::middleware_authorization;
    let ghost supplied_grants = observed;
    let supplied = middleware_authorization(Some(observed));
    assert(supplied == supplied_grants); // checks middleware_authorization_rule with check_middleware_authorization in middleware_caller_admission_requires_the_exact_subject
    let omitted = middleware_authorization(None);
    assert(cma_types::authz::granted_set(&omitted) == Set::empty());
}

pub fn check_optional_caller(caller: u8, refusal: u16) {
    use cma_api_rest::identity_custody::optional_caller;
    let authenticated = optional_caller(Ok::<_, u16>(caller));
    assert(authenticated == Some(caller)); // checks optional_caller_rule with check_optional_caller in middleware_caller_admission_requires_the_exact_subject
    let unauthenticated = optional_caller(Err::<u8, _>(refusal));
    assert(unauthenticated.is_none());
}

pub fn check_optional_resource() {
    use cma_api_rest::identity_custody::optional_resource;
    let present = optional_resource(true);
    assert(present is Required); // checks optional_resource_rule with check_optional_resource in resource_caller_distinguishes_absence_from_invalid_present_context
    let absent = optional_resource(false);
    assert(absent is Absent);
}

pub fn check_request_handoff(permit: u8, drain: u16) {
    use cma_api_rest::identity_custody::{request_handoff, RequestHandoff};
    let drain_only = request_handoff(None::<u8>, Some(drain));
    assert(drain_only == RequestHandoff::Unscoped(Some(drain))); // checks request_handoff_rule with check_request_handoff in request_handoff_requires_a_permit_and_preserves_the_drain
    let active = request_handoff(Some(permit), Some(drain));
    let permit_only = request_handoff(Some(permit), None::<u16>);
    let absent = request_handoff(None::<u8>, None::<u16>);
    assert(active == RequestHandoff::ScopedWithDrain(permit, drain));
    assert(permit_only == RequestHandoff::Scoped(permit));
    assert(absent == RequestHandoff::Unscoped(None));
}

pub fn check_legacy_command_source(actor: &cma_types::resource_access::ResourceActor) {
    use cma_api_rest::identity_custody::{legacy_command_source, LegacyCommandSource};
    use cma_types::resource_access::ResourceActor;
    let source = legacy_command_source(actor);
    if let ResourceActor::Api { delegation_id, .. } = actor {
        assert(delegation_id.is_some() ==> source.is_none()); // checks legacy_command_source_rule with check_legacy_command_source in legacy_command_source_accepts_only_direct_attribution
        assert(delegation_id.is_none() ==> source == Some(LegacyCommandSource::Api));
    }
    assert(actor is Human ==> source == Some(LegacyCommandSource::UserInterface));
    assert(actor is Trigger || actor is Channel ==> source.is_none());
}

pub fn check_legacy_command_binding(
    receipt: cma_api_rest::identity_custody::LegacyCommandReceipt<'_>,
    event_cursor: u64,
    turn: u64,
    operation: u64,
) {
    use cma_api_rest::identity_custody::{
        legacy_command_binding, LegacyCommandBinding, LegacyCommandReceipt,
    };
    let other = LegacyCommandReceipt { event_cursor, ..receipt };
    let planned = legacy_command_binding(receipt, other, Some(turn), Some(operation));
    assert(event_cursor != receipt.event_cursor ==> planned is WrongReceipt); // checks legacy_command_binding_rule with check_legacy_command_binding in legacy_command_binding_checks_receipt_before_sequences
    assert(event_cursor == receipt.event_cursor
        ==> planned == LegacyCommandBinding::Bound(turn, operation));
    let missing_operation = legacy_command_binding(receipt, receipt, Some(turn), None);
    let missing_turn = legacy_command_binding(receipt, receipt, None, Some(operation));
    assert(missing_operation is Unbound && missing_turn is Unbound);
}

pub fn check_legacy_command_key(key: &str) {
    use cma_api_rest::identity_custody::{legacy_command_key, LegacyCommandKey};
    let duplicate = legacy_command_key(2, Some(Ok::<_, ()>(key)));
    assert(duplicate is Refuse); // checks legacy_command_key_rule with check_legacy_command_key in legacy_key_headers_refuse_duplicates_and_preserve_the_one_decoded_value
    let valid = legacy_command_key(1, Some(Ok::<_, ()>(key)));
    assert(valid == LegacyCommandKey::Retain(key));
    let absent = legacy_command_key::<()>(0, None);
    assert(absent is Generate);
    let opaque = legacy_command_key(1, Some(Err(())));
    assert(opaque is Refuse);
}


pub fn check_request_caller_identity() {
    use cma_api_rest::identity_custody::same_request_caller;
    use cma_types::Capability::{ReadEventLog, UseOwnSandboxes};
    let own = [UseOwnSandboxes];
    let log = [ReadEventLog];
    let matching = same_request_caller("subject-a", own.into_iter(), "subject-a", own.into_iter());
    let wrong_grant = same_request_caller("subject-a", own.into_iter(), "subject-a", log.into_iter());
    let wrong_subject = same_request_caller("subject-a", own.into_iter(), "subject-b", own.into_iter());
    assert(!wrong_grant); // checks request_caller_identity_rule with check_request_caller_identity in resource_caller_distinguishes_absence_from_invalid_present_context
    let extra_grant = same_request_caller(
        "subject-a", own.into_iter(), "subject-a", [UseOwnSandboxes, ReadEventLog].into_iter(),
    );
    assert(matching && !wrong_subject && !extra_grant);
}

pub fn check_command_inputs(credential: u8, service: u16) {
    use cma_api_rest::identity_custody::{command_inputs, CommandInputRefusal};
    let missing_both = command_inputs::<u8, u16>(None, None);
    assert(missing_both == Err(CommandInputRefusal::MissingCredential)); // checks command_inputs_rule with check_command_inputs in legacy_command_inputs_keep_refusal_priority
    let missing_service = command_inputs::<u8, u16>(Some(credential), None);
    let ready = command_inputs(Some(credential), Some(service));
    assert(missing_service == Err(CommandInputRefusal::MissingService));
    assert(ready == Ok((credential, service)));
}

pub fn check_native_endpoint(endpoint: &[u8], facts: cma_api_rest::NativeEndpointFacts) {
    use cma_api_rest::{native_endpoint_allowed, NativeEndpointFacts, NativeEndpointIp};

    let accepted = native_endpoint_allowed(endpoint, facts);
    let ghost local = match facts.host_ip {
        Some(NativeEndpointIp::V4(ip)) => ip@[0] == 127,
        Some(NativeEndpointIp::V6(ip)) => ip@ =~= seq![0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        None => false,
    };
    assert(accepted ==> endpoint@.len() <= 2048
        && endpoint@ == facts.normalized@ && facts.host.is_some());
    assert(accepted ==> facts.scheme@ == "https"@ || (facts.scheme@ == "http"@ && local));
    assert(accepted ==> facts.username@.len() == 0); // checks native_endpoint_rule with check_native_endpoint in native_endpoint_requires_canonical_authority_and_local_plain_http
    assert(accepted ==> facts.password.is_none() && facts.query.is_none()
        && facts.fragment.is_none() && facts.port != Some(0));
    assert(endpoint@.len() <= 2048 && endpoint@ == facts.normalized@ && facts.host.is_some()
        && (facts.scheme@ == "https"@ || facts.scheme@ == "http"@ && local)
        && facts.username@.len() == 0 && facts.password.is_none() && facts.query.is_none()
        && facts.fragment.is_none() && facts.port != Some(0) ==> accepted);

    let https = NativeEndpointFacts {
        normalized: b"https://example.test/", host: Some("example.test"), host_ip: None,
        scheme: "https", username: "", password: None, query: None, fragment: None, port: None,
    };
    let http = NativeEndpointFacts {
        normalized: b"http://127.42.0.1/", host: Some("127.42.0.1"),
        host_ip: Some(NativeEndpointIp::V4([127, 42, 0, 1])), scheme: "http", ..https
    };
    let remote = NativeEndpointFacts {
        normalized: b"http://192.0.2.1/", host: Some("192.0.2.1"),
        host_ip: Some(NativeEndpointIp::V4([192, 0, 2, 1])), ..http
    };
    let named = NativeEndpointFacts {
        normalized: b"https://user@example.test/", username: "user", ..https
    };
    let valid = native_endpoint_allowed(https.normalized, https);
    let loopback = native_endpoint_allowed(http.normalized, http);
    let rejected_remote = native_endpoint_allowed(remote.normalized, remote);
    let rejected_named = native_endpoint_allowed(named.normalized, named);
    proof {
        reveal_strlit("");
        reveal_strlit("user");
    }
    assert(valid && loopback && !rejected_remote && !rejected_named);
}


pub fn check_bootstrap_proof_action(period: Result<Option<cma_api_rest::creation_key::KeyPeriod>, cma_api_rest::creation_key::IdentityError>) {
    use cma_api_rest::creation_key::{bootstrap_proof_action, BootstrapProofAction, IdentityError, KeyPeriod};
    let result = bootstrap_proof_action(period);
    let mismatch = bootstrap_proof_action(Err(IdentityError::Mismatch));
    assert((period == Err(IdentityError::Mismatch) ==> result is CheckAdmittedPayload) && mismatch is CheckAdmittedPayload); // checks bootstrap_proof_action_rule with check_bootstrap_proof_action in bootstrap_creation_proof_keeps_admitted_mismatch_distinct
    assert(period == Err(IdentityError::Invalid) ==> result is RejectInvalid);
    assert(period is Ok ==> result is Continue);

    let ordinary = bootstrap_proof_action(Ok(None));
    let covered = bootstrap_proof_action(Ok(Some(KeyPeriod { epoch: "current", day: 12 })));
    let invalid = bootstrap_proof_action(Err(IdentityError::Invalid));
    assert(ordinary == BootstrapProofAction::Continue && covered == ordinary);
    assert(invalid == BootstrapProofAction::RejectInvalid);
}

pub fn check_bootstrap_proof_status(mismatch: bool) {
    use cma_api_rest::creation_key::bootstrap_proof_status;
    let status = bootstrap_proof_status(mismatch);
    let known = bootstrap_proof_status(true);
    assert((mismatch ==> status == 422) && known == 422); // checks bootstrap_proof_status_rule with check_bootstrap_proof_status in bootstrap_creation_proof_keeps_admitted_mismatch_distinct
    assert(!mismatch ==> status == 409);
    let unknown = bootstrap_proof_status(false);
    assert(unknown == 409);
}

pub fn check_creation_identity_http_status(error: cma_api_rest::creation_key::IdentityError) {
    use cma_api_rest::creation_key::{creation_identity_http_status, IdentityError};
    let status = creation_identity_http_status(error);
    let invalid = creation_identity_http_status(IdentityError::Invalid);
    assert((error is Invalid ==> status == 400) && invalid == 400); // checks creation_identity_http_status_rule with check_creation_identity_http_status in creation_refusal_preserves_wire_status_and_problem
    let mismatch = creation_identity_http_status(IdentityError::Mismatch);
    assert((error is Mismatch ==> status == 409) && mismatch == 409);
}

pub fn check_creation_problem_metadata(status: u16) {
    use cma_api_rest::creation_key::creation_problem_metadata;
    let metadata = creation_problem_metadata(status);
    let reused = creation_problem_metadata(422);
    assert((status == 422 ==> metadata.0@ == "idempotency_key_reused"@ && metadata.1@ == "The idempotency key was already used for a different creation request."@) && reused.0@ == "idempotency_key_reused"@ && reused.1@ == "The idempotency key was already used for a different creation request."@); // checks creation_problem_metadata_rule with check_creation_problem_metadata in creation_refusal_preserves_wire_status_and_problem
    let unauthorized = creation_problem_metadata(401);
    assert(unauthorized.0@ == "not_authenticated"@ && unauthorized.1@ == "A verified owner identity is required."@);
    let missing = creation_problem_metadata(404);
    assert(missing.0@ == "creation_outcome_unavailable"@ && missing.1@ == "Creation evidence is temporarily unavailable."@);
}

pub fn check_creation_lookup_intake(authority: Option<u8>, request: Result<u16, ()>) {
    use cma_api_rest::creation_key::{creation_lookup_intake, CreationLookupRefusal};
    let result = creation_lookup_intake(authority, request);
    let invisible = creation_lookup_intake(None::<u8>, Err::<u16, ()>(()));
    assert((authority.is_none() ==> result == Err(CreationLookupRefusal::Unauthenticated)) && invisible == Err(CreationLookupRefusal::Unauthenticated)); // checks creation_lookup_intake_rule with check_creation_lookup_intake in creation_lookup_preserves_authority_before_decoder_and_reply_bounds
    let malformed = creation_lookup_intake(Some(9u8), Err::<u16, ()>(()));
    let accepted = creation_lookup_intake(Some(9u8), Ok::<u16, ()>(43u16));
    assert(malformed == Err(CreationLookupRefusal::Malformed));
    assert(accepted == Ok((9u8, 43u16)));
}

pub fn check_creation_lookup_body(body: &[u8]) {
    use cma_api_rest::creation_key::creation_lookup_body_fits;
    let accepted = creation_lookup_body_fits(body);
    let full = creation_lookup_body_fits(&[0u8; 2048]);
    assert((body@.len() == 2048 ==> accepted) && full); // checks creation_lookup_body_rule with check_creation_lookup_body in creation_lookup_preserves_authority_before_decoder_and_reply_bounds
    let over = creation_lookup_body_fits(&[0u8; 2049]);
    assert((body@.len() > 2048 ==> !accepted) && !over);
}

pub fn check_creation_lookup_deadline(timed: Result<Result<u8, u16>, ()>) {
    use cma_api_rest::creation_key::creation_lookup_deadline;
    let result = creation_lookup_deadline(timed, 503u16);
    let completed_error = creation_lookup_deadline(Ok::<_, ()>(Err::<u8, _>(409u16)), 503u16);
    assert((timed is Ok && timed->Ok_0 is Err ==> result == timed->Ok_0) && completed_error == Err(409u16)); // checks creation_lookup_deadline_rule with check_creation_lookup_deadline in creation_lookup_preserves_authority_before_decoder_and_reply_bounds
    let success = creation_lookup_deadline(Ok::<_, ()>(Ok(3u8)), 503u16);
    let timeout = creation_lookup_deadline(Err::<Result<u8, u16>, ()>(()), 503u16);
    assert(success == Ok(3u8) && timeout == Err(503u16));
}

pub fn check_creation_submission_inputs(backend: Option<u8>, key: Option<u16>, digest: Option<u32>) {
    use cma_api_rest::creation_key::creation_submission_inputs;
    let result = creation_submission_inputs(backend, key, digest);
    let incomplete = creation_submission_inputs(None::<u8>, Some(7u16), None::<u32>);
    assert((backend.is_none() ==> result == Ok(None)) && incomplete == Ok(None)); // checks creation_submission_inputs_rule with check_creation_submission_inputs in creation_submission_reuses_only_receipts_for_its_operation
    let missing_digest = creation_submission_inputs(Some(3u8), Some(7u16), None::<u32>);
    assert(missing_digest == Err(()));
    let exact = creation_submission_inputs(Some(3u8), Some(7u16), Some(11u32));
    assert(exact == Ok(Some((3u8, 7u16, 11u32))));
}

pub fn check_creation_submission_receipt(
    receipt: cma_api_rest::creation_key::CreationBegin<u8>, id: String, bytes: Vec<u8>,
) {
    use cma_api_rest::creation_key::{
        creation_submission_receipt, CreationBegin, CreationSubmissionReceipt,
    };
    let ghost original_id = id@;
    let exact = creation_submission_receipt(
        "/api/v1/agents",
        CreationBegin::<u8>::Existing { operation_id: Some(id), cached_response: Some(bytes) },
    );
    let closed = creation_submission_receipt("/api/v1/sandboxes", CreationBegin::<u8>::Closed);
    let ghost expected_link = match &receipt {
        CreationBegin::Existing { operation_id: Some(bound), .. } => Some(bound@),
        _ => None,
    };
    let ghost expected_fence = match &receipt {
        CreationBegin::Acquired(fence) => Some(*fence),
        _ => None,
    };
    let ghost missing_link = match &receipt {
        CreationBegin::Existing { operation_id: None, .. } => true,
        _ => false,
    };
    let selected = creation_submission_receipt("/api/v1/agents", receipt);
    let ghost linked = match &selected {
        CreationSubmissionReceipt::LinkedAgent(observed) => Some(observed@),
        _ => None,
    };
    let ghost concrete = match &exact {
        CreationSubmissionReceipt::LinkedAgent(observed) => Some(observed@),
        _ => None,
    };
    assert((expected_link.is_some() ==> linked == expected_link) && concrete == Some(original_id)); // checks creation_submission_receipt_rule with check_creation_submission_receipt in creation_submission_reuses_only_receipts_for_its_operation
    assert(closed is Conflict && (missing_link ==> selected is Conflict));
    assert(expected_fence.is_some() ==> selected == CreationSubmissionReceipt::Acquired(expected_fence.unwrap()));
}


pub fn check_creation_lower_hex(value: &str, length: usize) {
    use cma_api_rest::creation_key::lower_hex;
    let accepted = lower_hex(value, length);
    let wrong_size = lower_hex("", 1);
    let empty = lower_hex("", 0);
    proof {
        reveal_strlit("");
        reveal_with_fuel(vstd::utf8::encode_utf8, 1);
    }
    assert((accepted ==> vstd::utf8::encode_utf8(value@).len() == length) && !wrong_size); // checks creation_lower_hex_rule with check_creation_lower_hex in creation_lower_hex_uses_the_original_byte_length
    assert(empty);
}

pub fn check_creation_identity_fields(owner: &str, deployment: &str, route: &str, key: &str, label: &str, digest: &str) {
    use cma_api_rest::creation_key::creation_identity_fields;
    let fields = creation_identity_fields(owner, deployment, route, key, label, digest);
    let exact = creation_identity_fields("owner", "deploy", "/api/v1/sandboxes", "key", "sha256-wire-v1", "wire");
    assert(fields@[1] == owner && fields@[2] == deployment && exact@[1] == "owner" && exact@[2] == "deploy"); // checks creation_identity_fields_rule with check_creation_identity_fields in creation_identity_fields_keep_wire_order
    assert(fields@[0]@ == "cma-creation-identity-v1"@ && fields@[3]@ == "POST"@);
    assert(fields@[4] == route && fields@[5] == key && fields@[6] == label && fields@[7] == digest);
}


pub fn check_creation_submission_fields(deployment: String, digest: String, replay: String) {
    use cma_api_rest::creation_key::creation_submission_fields;
    let ghost original_deployment = deployment@;
    let ghost original_digest = digest@;
    let ghost original_replay = replay@;
    let fields = creation_submission_fields(deployment, digest, Some(17u8), Some(replay));
    assert(fields.deployment@ == original_deployment && fields.wire_digest@ == original_digest); // checks creation_submission_fields_rule with check_creation_submission_fields in creation_submission_keeps_original_fields
    assert(fields.fence == Some(17u8) && fields.replay_operation_id.is_some() && fields.replay_operation_id.unwrap()@ == original_replay);
}

}

mod trigger_button_client;

mod deletion_client;

mod money_client;

mod release_client;

mod refusal_client;

mod operator_client;

mod admin_access_client;

mod document_read_client;

mod export_package_client;

mod revocation_read_client;

mod transfer_wait_client;

mod admin_money_failure_client;

mod admin_permission_client;

mod audit_filter_client;

mod agent_file_client;

mod agent_profile_client;

mod sandbox_profile_client;

mod marketplace_profile_client;

mod binding_route_client;
