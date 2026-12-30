use cma_api_rest::{request_activity_plan, ticket_redeemable, OutcomeCodeEdit, RequestActivity, RequestActivityPlan};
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

pub fn check_account_deletion_authority<T>(evidence: Option<T>, binding_key: bool) {
    use cma_api_rest::{account_deletion_authority, AccountDeletionAuthority};

    let ghost original = evidence;
    let answer = account_deletion_authority(binding_key, evidence);
    match answer {
        AccountDeletionAuthority::Refused => assert(binding_key),
        AccountDeletionAuthority::CheckOwner(evidence) => {
            assert(!binding_key && evidence == original); // checks account_deletion_authority_rule with check_account_deletion_authority in account_deletion_preserves_authority_and_input_refusal_order
        }
    }
    let refused = account_deletion_authority(true, Some(37u8));
    let missing = account_deletion_authority(false, None::<u8>);
    let supplied = account_deletion_authority(false, Some(37u8));
    assert(refused is Refused);
    assert(missing == AccountDeletionAuthority::CheckOwner(None));
    assert(supplied == AccountDeletionAuthority::CheckOwner(Some(37u8)));
}

pub fn check_account_deletion_admission<A, B, E>(
    evidence: Option<A>,
    key: String,
    body: B,
    invalid: E,
) {
    use cma_api_rest::{plan_account_deletion, AccountDeletionAdmissionError, IdempotencyProblem};

    let ghost original = (evidence, key, body);
    let accepted = plan_account_deletion::<_, _, u8>(false, evidence, Ok(key), Ok(body));
    assert(accepted == Ok(original));

    let denied = plan_account_deletion::<u8, u8, _>(
        true, Some(7), Err(IdempotencyProblem::Missing), Err(invalid),
    );
    assert(denied == Err(AccountDeletionAdmissionError::OwnerSessionRequired)); // checks account_deletion_admission_rule with check_account_deletion_admission in account_deletion_preserves_authority_and_input_refusal_order
    let no_key = plan_account_deletion::<u8, u8, _>(
        false, None, Err(IdempotencyProblem::Missing), Err(43u8),
    );
    assert(no_key == Err(AccountDeletionAdmissionError::Key(IdempotencyProblem::Missing)));
    let wrong_body = plan_account_deletion::<u8, u8, _>(
        false, None, Ok("request".to_owned()), Err(43u8),
    );
    assert(wrong_body == Err(AccountDeletionAdmissionError::Body(43u8)));
    let request_key = "delete".to_owned();
    let ghost expected_key = request_key;
    let ready = plan_account_deletion::<u8, u8, u8>(
        false, Some(7), Ok(request_key), Ok(37),
    );
    assert(ready == Ok((Some(7), expected_key, 37)));
}

pub fn check_account_deletion_acknowledgement(value: &[u8]) {
    use cma_api_rest::account_deletion_acknowledged;

    let accepted = account_deletion_acknowledged(Some(value));
    assert(accepted <==> value@ == b"irreversible"@); // checks account_deletion_acknowledgement_rule with check_account_deletion_acknowledgement in account_deletion_preserves_authority_and_input_refusal_order
    let yes = account_deletion_acknowledged(Some(b"irreversible"));
    let absent = account_deletion_acknowledged(None);
    assert(yes && !absent);
}

pub fn check_account_deletion_problem(refusal: cma_api_rest::AccountDeletionRefusal) {
    use cma_api_rest::{account_deletion_problem_metadata, AccountDeletionRefusal};

    let ghost recovery = refusal is RecoveryRequired;
    let ghost durable_state = refusal is Invalid || refusal is Conflict || refusal is StaleFence || refusal is Store;
    let (status, _, code, detail) = account_deletion_problem_metadata(refusal);
    assert(recovery ==> status == 409 && code == "idempotency_recovery_required"
        && detail == "Replay this request with the same Idempotency-Key to reconcile its durable acceptance."); // checks account_deletion_problem_rule with check_account_deletion_problem in account_deletion_problem_preserves_exact_http_metadata

    assert(durable_state ==> status == 503 && code == "store_failed");

    let blocked = account_deletion_problem_metadata(AccountDeletionRefusal::RequiresOwnerSession);
    let read = account_deletion_problem_metadata(AccountDeletionRefusal::NotFound);
    let recovery = account_deletion_problem_metadata(AccountDeletionRefusal::RecoveryRequired);
    let store = account_deletion_problem_metadata(AccountDeletionRefusal::Store);
    assert(blocked.0 == 403 && blocked.2 == "account_deletion_requires_owner_session");
    assert(read.0 == 404 && read.2 == "account_deletion_not_found");
    assert(recovery.0 == 409 && recovery.2 == "idempotency_recovery_required");
    assert(store.0 == 503 && store.2 == "store_failed");
}

pub fn check_owner_redemption(
    caller_matches: bool,
    principal_valid: bool,
    source: cma_api_rest::ResourceCredentialClass,
    actor: &cma_types::resource_access::ResourceActor,
    subject: cma_types::SubjectId,
    api_subject: cma_types::SubjectId,
    grant: String,
) {
    use cma_api_rest::{owner_redemption_allowed, ResourceCredentialClass};
    use cma_types::resource_access::ResourceActor;

    let ghost personal_custody = source is Retained || source is Independent;
    let ghost nondelegated_api = match actor {
        ResourceActor::Api { delegation_id, .. } => delegation_id.is_none(),
        _ => false,
    };
    let allowed = owner_redemption_allowed(caller_matches, principal_valid, source, actor);
    assert(allowed ==> actor is Human || nondelegated_api); // checks owner_redemption_rule with check_owner_redemption in owner_redemption::both_routes_require_matching_valid_owner_custody_and_actor
    assert(allowed ==> caller_matches && principal_valid && personal_custody);
    assert(caller_matches && principal_valid && personal_custody
        && (actor is Human || nondelegated_api) ==> allowed);

    let human = ResourceActor::Human { subject };
    let delegated = ResourceActor::Api { subject: api_subject, delegation_id: Some(grant) };
    let retained = owner_redemption_allowed(true, true, ResourceCredentialClass::Retained, &human);
    let scoped = owner_redemption_allowed(true, true, ResourceCredentialClass::Binding, &human);
    let delegated = owner_redemption_allowed(true, true, ResourceCredentialClass::Independent, &delegated);
    assert(retained && !scoped && !delegated);
}

pub fn check_recovery_credential(
    binding_auth: bool, source: Option<cma_api_rest::ResourceCredentialClass>,
) {
    use cma_api_rest::{recovery_credential_allowed, ResourceCredentialClass};

    let ghost restricted = source.is_some() &&
        (source.unwrap() is Binding || source.unwrap() is RequestBoundRead);
    let accepted = recovery_credential_allowed(binding_auth, source);
    assert(accepted ==> !binding_auth && !restricted); // checks recovery_credential_rule with check_recovery_credential in capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity
    let legacy = recovery_credential_allowed(false, None);
    let retained = recovery_credential_allowed(false, Some(ResourceCredentialClass::Retained));
    let binding_method = recovery_credential_allowed(true, None);
    let binding_scope = recovery_credential_allowed(false, Some(ResourceCredentialClass::Binding));
    let single_read = recovery_credential_allowed(false, Some(ResourceCredentialClass::RequestBoundRead));
    assert(legacy && retained && !binding_method && !binding_scope && !single_read);
}

pub fn check_recovery_deadline<T>(value: T) {
    use cma_api_rest::retain_recovery_deadline;

    let ghost supplied = value;
    let live = retain_recovery_deadline(Some((value, false)));
    assert(live.is_ok() && live.unwrap() == Some(supplied)); // checks recovery_deadline_rule with check_recovery_deadline in capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity

    let live = retain_recovery_deadline(Some((37u8, false)));
    let expired = retain_recovery_deadline(Some((37u8, true)));
    let unbounded = retain_recovery_deadline::<u8>(None);
    assert(live.is_ok() && live.unwrap() == Some(37u8));
    assert(expired.is_err() && unbounded.is_ok() && unbounded.unwrap().is_none());
}

pub fn check_admin_admission_command<S, T>(
    authority: Result<(), cma_types::CoreError>,
    service: Option<S>,
    body: Option<T>,
    unavailable: &str,
    invalid: &str,
) {
    use cma_api_rest::plan_admin_admission_command;
    use cma_types::CoreError;

    let ghost authority_in = authority;
    let ghost service_in = service;
    let ghost body_in = body;
    let received = plan_admin_admission_command(authority, service, body, unavailable, invalid);
    assert(authority_in.is_err() ==> received == Err(authority_in.unwrap_err())); // checks admin_admission_command_rule with check_admin_admission_command in admin_admission_command_preserves_authority_service_and_json_precedence
    assert(received.is_ok() <==> authority_in.is_ok() && service_in.is_some() && body_in.is_some());
    assert(received.is_ok() ==> received == Ok((service_in.unwrap(), body_in.unwrap())));
    assert(authority_in.is_ok() && service_in.is_none() ==> match received {
        Err(CoreError::RuntimeUnavailable(message)) => message@ == unavailable@,
        _ => false,
    });
    assert(authority_in.is_ok() && service_in.is_some() && body_in.is_none() ==> match received {
        Err(CoreError::InvalidRequest(message)) => message@ == invalid@,
        _ => false,
    });

    let ready = plan_admin_admission_command(Ok(()), Some(13u8), Some(29u16), unavailable, invalid);
    let forbidden = plan_admin_admission_command::<u8, u16>(Err(CoreError::Forbidden), None, None, unavailable, invalid);
    assert(ready == Ok((13u8, 29u16)) && forbidden == Err(CoreError::Forbidden));
}

pub fn check_activity_filter_query(query: cma_types::ActivityQuery) {
    use cma_api_rest::activity_filter_query;
    use cma_types::{ActivityAction, ActivityChannel, ActivityQuery, ActivityResult};

    let ghost original = query;
    let binding = activity_filter_query(query);
    assert(binding.actor == original.actor && binding.action == original.action); // checks activity_filter_query_rule with check_activity_filter_query in activity_cursor_binds_the_filter_and_preserves_the_exact_position
    assert(binding.result == original.result && binding.channel == original.channel);
    assert(binding.recorded_from == original.recorded_from && binding.recorded_before == original.recorded_before);
    assert(binding.requests_only == original.requests_only && binding.exclude_successful_reads == original.exclude_successful_reads);
    assert(binding.limit == 50 && binding.cursor.is_none());

    let mut example = ActivityQuery::default();
    example.action = Some(ActivityAction::Read);
    example.channel = Some(ActivityChannel::Web);
    example.result = Some(ActivityResult::Refused);
    example.requests_only = true;
    example.limit = 200;
    let actual = activity_filter_query(example);
    assert(actual.action == Some(ActivityAction::Read) && actual.channel == Some(ActivityChannel::Web));
    assert(actual.result == Some(ActivityResult::Refused) && actual.requests_only);
    assert(actual.limit == 50 && actual.cursor.is_none());
}

pub fn check_activity_cursor_evidence(cursor: &[u8]) {
    use cma_api_rest::{activity_cursor_evidence, ActivityCursor};

    let evidence = activity_cursor_evidence(cursor);
    match evidence {
        ActivityCursor::Versioned { binding, position_start } => {
            assert(binding@ == cursor@.subrange(3, position_start as int - 1)); // checks activity_cursor_evidence_rule with check_activity_cursor_evidence in activity_cursor_binds_the_filter_and_preserves_the_exact_position
            assert(4 <= position_start <= cursor@.len());
            assert(cursor@[position_start as int - 1] == b':');
            assert(forall|i: int| 3 <= i < position_start as int - 1 ==> #[trigger] cursor@[i] != b':');
        }
        ActivityCursor::Legacy => {
            assert(cursor@.len() < 3 || cursor@[0] != b'v' || cursor@[1] != b'2' || cursor@[2] != b':');
        }
        ActivityCursor::Malformed => {
            assert(forall|i: int| 3 <= i < cursor@.len() ==> #[trigger] cursor@[i] != b':');
        }
    }

    let position = activity_cursor_evidence(&[b'v', b'2', b':', b':', b'p']);
    assert(match position {
        ActivityCursor::Versioned { binding, position_start } => binding@.len() == 0 && position_start == 4,
        _ => false,
    });
    let malformed = activity_cursor_evidence(&[b'v', b'2', b':']);
    assert(malformed is Malformed);
}

pub fn check_activity_cursor_position(query: &cma_types::ActivityQuery, filter: &[u8], binding: &[u8], start: usize) {
    use cma_api_rest::{activity_cursor_position, ActivityCursor};
    use cma_types::ActivityQuery;

    let versioned = activity_cursor_position(query, filter, ActivityCursor::Versioned { binding, position_start: start });
    assert(binding@ == filter@ ==> versioned == Some(start));
    assert(binding@ != filter@ ==> versioned.is_none()); // checks activity_cursor_position_rule with check_activity_cursor_position in activity_cursor_binds_the_filter_and_preserves_the_exact_position
    let legacy = activity_cursor_position(query, filter, ActivityCursor::Legacy);
    assert(legacy.is_some() ==> legacy == Some(0) && !query.requests_only
        && query.channel.is_none() && query.result.is_none()
        && query.recorded_from.is_none() && query.recorded_before.is_none());

    let mut example = ActivityQuery::default();
    let open = activity_cursor_position(&example, &[b'a'], ActivityCursor::Legacy);
    assert(open == Some(0));
    example.requests_only = true;
    let refused = activity_cursor_position(&example, &[b'a'], ActivityCursor::Legacy);
    let matched = activity_cursor_position(&example, &[b'a'], ActivityCursor::Versioned { binding: &[b'a'], position_start: 5 });
    assert(refused.is_none() && matched == Some(5));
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

pub fn check_recovery_command_result<T, E, Timeout>(timed: Result<Result<T, E>, Timeout>, unavailable: E) {
    use cma_api_rest::recovery_command_result;

    let ghost completed = timed;
    let ghost timeout_error = unavailable;
    let response = recovery_command_result(timed, unavailable);
    assert(completed.is_err() ==> response == Err(timeout_error)); // checks recovery_command_result_rule with check_recovery_command_result in capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity
    assert(completed.is_ok() ==> Ok(response) == completed);

    let success = recovery_command_result(Ok::<_, ()>(Ok(37u8)), 503u16);
    let refused = recovery_command_result(Ok::<_, ()>(Err::<u8, _>(409u16)), 503u16);
    let timed_out = recovery_command_result(Err::<Result<u8, u16>, _>(()), 503u16);
    assert(success == Ok(37u8) && refused == Err(409u16) && timed_out == Err(503u16));
}

pub fn check_recovery_request(path: &[u8], agent: &[u8], valid: bool) {
    use cma_api_rest::recovery_request_allowed;

    let accepted = recovery_request_allowed(path, agent, valid);
    assert(accepted ==> valid && path@ == agent@); // checks recovery_request_rule with check_recovery_request in capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity
    let target: &[u8] = &[b'a'];
    let other: &[u8] = &[b'a', b'b'];
    let matching = recovery_request_allowed(target, target, true);
    let invalid = recovery_request_allowed(target, target, false);
    let foreign = recovery_request_allowed(target, other, true);
    assert(target@.len() != other@.len());
    assert(matching && !invalid && !foreign);
}

pub fn check_recovery_receipt_key<T>(
    key: Option<T>, original: cma_api_rest::RecoveryRequestIdentity, recorded: cma_api_rest::RecoveryRequestIdentity,
) {
    use cma_api_rest::{recovery_receipt_key, RecoveryRequestIdentity};
    let ghost supplied = key;
    let ghost same = original.agent_id@ == recorded.agent_id@
        && original.creation_key@ == recorded.creation_key@
        && original.creation_fingerprint@ == recorded.creation_fingerprint@
        && original.failure_seq == recorded.failure_seq
        && original.requested_at@ == recorded.requested_at@;
    let chosen = recovery_receipt_key(key, original, recorded);
    assert(chosen.is_some() ==> same && chosen == supplied); // checks recovery_receipt_key_rule with check_recovery_receipt_key in recovery_receipt_preserves_key_and_admitted_retry_time
    assert(same ==> chosen == supplied);
    let request = RecoveryRequestIdentity {
        agent_id: "agent", creation_key: "original", creation_fingerprint: "fingerprint",
        failure_seq: 7, requested_at: "2026-01-01T00:00:00Z",
    };
    let changed = RecoveryRequestIdentity { failure_seq: 8, ..request };
    let valid = recovery_receipt_key(Some(73u8), request, request);
    let foreign = recovery_receipt_key(Some(73u8), request, changed);
    let missing = recovery_receipt_key::<u8>(None, request, request);
    assert(valid == Some(73u8) && foreign.is_none() && missing.is_none());
}

pub fn check_recovery_receipt_retry<T>(phase: cma_api_rest::RecoveryReceiptPhase, ready_at: T) {
    use cma_api_rest::{recovery_receipt_retry_at, RecoveryReceiptPhase};
    let ghost admitted = phase is Admitted;
    let ghost original = ready_at;
    let retry = recovery_receipt_retry_at(phase, ready_at);
    assert(retry.is_some() <==> admitted); // checks recovery_receipt_retry_rule with check_recovery_receipt_retry in recovery_receipt_preserves_key_and_admitted_retry_time
    assert(retry.is_some() ==> retry.unwrap() == original);

    let waiting = recovery_receipt_retry_at(RecoveryReceiptPhase::Admitted, 37u8);
    let attaching = recovery_receipt_retry_at(RecoveryReceiptPhase::Attaching, 37u8);
    let completed = recovery_receipt_retry_at(RecoveryReceiptPhase::Completed, 37u8);
    let superseded = recovery_receipt_retry_at(RecoveryReceiptPhase::Superseded, 37u8);
    assert(waiting == Some(37u8) && attaching.is_none() && completed.is_none() && superseded.is_none());
}

pub fn check_recovery_unrecorded_commit(commit: cma_api_rest::RecoveryUnrecordedCommit) {
    use cma_api_rest::{recovery_unrecorded_commit, RecoveryUnrecordedCommit};

    let ghost uncertain = commit is Unknown;
    let result = recovery_unrecorded_commit(commit);
    assert(uncertain ==> result == (202, "unknown")); // checks recovery_unrecorded_commit_rule with check_recovery_unrecorded_commit in recovery_receipt_preserves_key_and_admitted_retry_time
    assert(!uncertain ==> result == (409, "known_abort"));

    let unknown = recovery_unrecorded_commit(RecoveryUnrecordedCommit::Unknown);
    let aborted = recovery_unrecorded_commit(RecoveryUnrecordedCommit::KnownAbort);
    assert(unknown == (202, "unknown") && aborted == (409, "known_abort"));
}

pub fn check_recovery_problem(refusal: cma_api_rest::RecoveryRefusal) {
    use cma_api_rest::{recovery_problem_metadata, RecoveryRefusal};

    let ghost retry = refusal is Unavailable;
    let result = recovery_problem_metadata(refusal);
    assert(retry ==> result.0 == 503 && result.1 == "capacity_recovery_unavailable"
        && result.2 == "Retry the unchanged original request to reconcile its outcome."); // checks recovery_problem_rule with check_recovery_problem in capacity_recovery_rejects_scoped_credentials_and_foreign_request_identity

    let hidden = recovery_problem_metadata(RecoveryRefusal::Unauthorized);
    let unavailable = recovery_problem_metadata(RecoveryRefusal::Unavailable);
    let invalid = recovery_problem_metadata(RecoveryRefusal::InvalidEvidence);
    assert(hidden == (404, "capacity_recovery_unavailable", "Agent recovery is unavailable."));
    assert(unavailable.0 == 503 && unavailable.1 == hidden.1);
    assert(invalid.0 == 409 && invalid.1 == "capacity_recovery_conflict");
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

pub fn check_verified_caller(
    subject: cma_types::SubjectId,
    authority: cma_types::Authorization,
) {
    use cma_api_rest::bind_verified_caller;
    use cma_types::{authz::granted_set, Capability, SubjectId};

    let ghost identity = subject;
    let ghost expected = authority;
    let bound = bind_verified_caller(subject, Some(authority));
    assert(bound.subject == identity && bound.authorization == expected); // checks verified_caller_rule with check_verified_caller in authenticated_request_preserves_identity_and_uses_default_deny

    let anonymous_grants = bind_verified_caller(SubjectId("example".to_owned()), None);
    assert(anonymous_grants.subject.0@ == "example"@);
    assert(!granted_set(&anonymous_grants.authorization).contains(Capability::ReadActivityLog));
}

pub fn check_resolved_caller(
    subject: cma_types::SubjectId,
    authorization: cma_types::Authorization,
    unbound_authority: cma_types::Authorization,
    requested: cma_types::Capability,
) {
    use cma_api_rest::resolve_verified_caller;
    use cma_types::{authz::granted_set, SubjectId};

    let ghost expected_subject = subject;
    let ghost expected_authority = authorization;
    let missing_subject = resolve_verified_caller(None, Some(unbound_authority));
    assert(missing_subject.is_none()); // checks resolved_caller_rule with check_resolved_caller in authenticated_request_preserves_identity_and_uses_default_deny

    let caller = resolve_verified_caller(Some(subject), Some(authorization));
    assert(caller.is_some());
    assert(caller.unwrap().subject == expected_subject);
    assert(caller.unwrap().authorization == expected_authority);

    let default_deny = resolve_verified_caller(Some(SubjectId("verified".to_owned())), None);
    assert(default_deny.is_some() && default_deny.unwrap().subject.0@ == "verified"@);
    assert(!granted_set(&default_deny.unwrap().authorization).contains(requested));
}

pub fn check_verified_resource_context<T>(context: T, principal_valid: bool, caller_matches: bool) {
    use cma_api_rest::verify_resource_context;

    let ghost original = context;
    let verified = verify_resource_context(context, principal_valid, caller_matches);
    if let Some(returned) = verified {
        assert(principal_valid && caller_matches && returned == original); // checks verified_resource_context_rule with check_verified_resource_context in resource_caller_preserves_context_and_refuses_mismatched_authority
    }

    let admitted = verify_resource_context(37u8, true, true);
    let wrong_caller = verify_resource_context(37u8, true, false);
    let invalid_principal = verify_resource_context(37u8, false, true);
    assert(admitted == Some(37u8));
    assert(wrong_caller == None && invalid_principal == None);
}

pub fn check_entry_placement(
    public_id: &[u8], timestamp: &[u8], placement: &[u8], now: u64,
) {
    use cma_api_rest::creation_key::decimal_day_value;
    use cma_api_rest::{entry_cookie_placement, entry_timestamp_digits};

    let result = entry_cookie_placement(public_id, timestamp, placement, now);
    if let Some(chosen) = result {
        let ghost time = decimal_day_value(entry_timestamp_digits(timestamp@));
        assert(chosen@ == placement@ && time <= now && now as int <= time + 600); // checks entry_placement_rule with check_entry_placement in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    }

    let trigger: &[u8] = &[b'p', b'u', b'b', b'_'];
    let placement: &[u8] = &[b'p', b'l', b'c', b'_'];
    let zero: &[u8] = &[b'0'];
    let accepted = entry_cookie_placement(trigger, zero, placement, 600);
    let expired = entry_cookie_placement(trigger, zero, placement, 601);
    reveal_with_fuel(decimal_day_value, 3);
    assert(decimal_day_value(zero@) == 0);
    assert(accepted.is_some() && accepted.unwrap()@ == placement@ && expired.is_none());
}

proof fn untrimmed_entry_cookie_prefix(member: Seq<u8>, leading: Seq<u8>)
    requires cma_api_rest::leading_ows_rule(member, leading),
        member.len() == 0 || !cma_api_rest::ows(member[0]),
    ensures leading == member,
{
    let start = (member.len() - leading.len()) as int;
    if start > 0 {
        assert(member.subrange(0, start)[0] == member[0]);
        assert(cma_api_rest::ows(member[0]));
    }
    assert(member.subrange(0, member.len() as int) =~= member);
}

proof fn untrimmed_entry_cookie_suffix(member: Seq<u8>, body: Seq<u8>)
    requires cma_api_rest::trailing_ows_rule(member, body),
        member.len() == 0 || !cma_api_rest::ows(member[member.len() as int - 1]),
    ensures body == member,
{
    let n = member.len() as int;
    let end = body.len() as int;
    if end < n {
        assert(member.subrange(end, n)[n - 1 - end] == member[n - 1]);
        assert(cma_api_rest::ows(member[n - 1]));
    }
    assert(member.subrange(0, n) =~= member);
}

proof fn untrimmed_entry_cookie_member(member: Seq<u8>)
    requires member.len() == 0
        || (!cma_api_rest::ows(member[0]) && !cma_api_rest::ows(member[member.len() as int - 1]))
    ensures cma_api_rest::entry_cookie_trim(member, member),
        forall|body: Seq<u8>| #[trigger] cma_api_rest::entry_cookie_trim(member, body) ==> body == member
{
    let n = member.len() as int;
    assert(member.subrange(0, n) =~= member);
    assert(member.subrange(0, 0) =~= Seq::<u8>::empty());
    assert(member.subrange(n, n) =~= Seq::<u8>::empty());
    assert(cma_api_rest::leading_ows_rule(member, member));
    assert(cma_api_rest::trailing_ows_rule(member, member));
    assert(cma_api_rest::entry_cookie_trim(member, member));
    assert forall|body: Seq<u8>| #[trigger] cma_api_rest::entry_cookie_trim(member, body)
        implies body == member by {
        let leading = choose|left: Seq<u8>| cma_api_rest::leading_ows_rule(member, left)
            && cma_api_rest::trailing_ows_rule(left, body);
        untrimmed_entry_cookie_prefix(member, leading);
        untrimmed_entry_cookie_suffix(member, body);
    }
}

proof fn first_entry_cookie_sample(field: Seq<u8>, name: Seq<u8>)
    requires field == seq![b'k', b'=', b'1', b';', b'k', b'=', b'2'], name == seq![b'k']
    ensures cma_api_rest::entry_cookie_segment(field, 0, 3),
        cma_api_rest::entry_cookie_has_name(field.subrange(0, 3), name),
        forall|value: Seq<u8>| #[trigger] cma_api_rest::entry_cookie_member_value(field.subrange(0, 3), name, value)
            ==> value == seq![b'1']
{
    use cma_api_rest::{entry_cookie_has_name, entry_cookie_member_value, entry_cookie_trim};
    let first = field.subrange(0, 3);
    let expected = seq![b'1'];
    assert forall|i: int| 0 <= i < 3 implies #[trigger] field[i] != b';' by {
        assert(field[0] == b'k' && field[1] == b'=' && field[2] == b'1');
    }
    assert(first =~= name + seq![b'='] + expected);
    untrimmed_entry_cookie_member(first);
    assert(entry_cookie_member_value(first, name, expected));
    assert(entry_cookie_has_name(first, name));
    assert forall|value: Seq<u8>| #[trigger] entry_cookie_member_value(first, name, value)
        implies value == expected by {
        let body = choose|body: Seq<u8>| #[trigger] entry_cookie_trim(first, body)
            && body == name + seq![b'='] + value;
        assert(body == first);
        assert(value =~= expected);
    }
}

pub fn check_entry_cookie_selection() {
    use cma_api_rest::{
        entry_cookie_has_name, entry_cookie_member_value, entry_cookie_segment, first_named_entry_cookie,
    };
    let field: &[u8] = &[b'k', b'=', b'1', b';', b'k', b'=', b'2'];
    let name: &[u8] = &[b'k'];
    let value = first_named_entry_cookie(field, name);
    proof {
        assert(name@ =~= seq![b'k']);
        assert(field@ =~= seq![b'k', b'=', b'1', b';', b'k', b'=', b'2']);
        first_entry_cookie_sample(field@, name@);
        assert(value.is_some());
        let (start, end) = choose|a: int, b: int| #[trigger] entry_cookie_segment(field@, a, b)
            && entry_cookie_member_value(field@.subrange(a, b), name@, value.unwrap()@)
            && (forall|earlier: int, last: int| #[trigger] entry_cookie_segment(field@, earlier, last)
                && earlier < a ==> !entry_cookie_has_name(field@.subrange(earlier, last), name@));
        assert(start == 0); // checks entry_cookie_selection_rule with check_entry_cookie_selection in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        if end > 3 {
            assert(field@[3] != b';');
        }
        assert(end == 3);
        assert(value.unwrap()@ =~= seq![b'1']);
    }
}

pub fn check_absent_entry_cookie(name: &[u8]) {
    use cma_api_rest::{entry_cookie_has_name, entry_cookie_segment, first_named_entry_cookie};
    let refused = first_named_entry_cookie(&[], name);
    proof {
        let empty = Seq::<u8>::empty();
        assert(empty.subrange(0, 0) =~= empty);
        untrimmed_entry_cookie_member(empty);
        assert forall|a: int, b: int| #[trigger] entry_cookie_segment(empty, a, b)
            implies !entry_cookie_has_name(empty.subrange(a, b), name@) by {
            assert(a == 0 && b == 0);
        }
        assert(refused.is_none());
    }
}

pub fn check_named_entry_cookie_member(member: &[u8], name: &[u8]) {
    use cma_api_rest::{entry_cookie_trim, named_entry_cookie_member};
    let result = named_entry_cookie_member(member, name);
    proof {
        if let Some(value) = result {
            let body = choose|body: Seq<u8>| #[trigger] entry_cookie_trim(member@, body)
                && body == name@ + seq![b'='] + value@
                && (forall|i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] != b'=');
            assert(forall|i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] != b'='); // checks entry_cookie_member_rule with check_named_entry_cookie_member in trigger_entry_intent_retains_consent_time_and_cookie_attributes
        }
    }
}

pub fn check_named_entry_cookie_member_present() {
    use cma_api_rest::named_entry_cookie_member;
    let member: &[u8] = &[b'k', b'=', b'1'];
    let name: &[u8] = &[b'k'];
    let accepted = named_entry_cookie_member(member, name);
    proof {
        let field = seq![b'k', b'=', b'1', b';', b'k', b'=', b'2'];
        assert(member@ =~= field.subrange(0, 3));
        assert(name@ =~= seq![b'k']);
        first_entry_cookie_sample(field, name@);
        assert(accepted.is_some() && accepted.unwrap()@ == seq![b'1']); // checks entry_cookie_member_rule with check_named_entry_cookie_member_present in trigger_entry_intent_retains_consent_time_and_cookie_attributes
    }
}

pub fn check_named_entry_cookie_member_absent() {
    use cma_api_rest::{entry_cookie_has_name, named_entry_cookie_member};
    let name: &[u8] = &[b'k'];
    let refused = named_entry_cookie_member(&[], name);
    proof {
        let empty = Seq::<u8>::empty();
        untrimmed_entry_cookie_member(empty);
        assert(!entry_cookie_has_name(empty, name@));
        assert(refused.is_none());
    }
}

}

verus! {

pub fn check_canary_problem(refusal: cma_api_rest::rest::runtime_canary::CanaryRefusal) {
    use cma_api_rest::rest::runtime_canary::CanaryRefusal;

    let ghost unresolved = refusal is Unavailable;
    let problem = refusal.metadata();
    assert(unresolved ==> problem == (503, "runtime-canary-unavailable", "Runtime canary persistence is unresolved. Retry this request with its original key.", "runtime_canary_unavailable")); // checks canary_problem_rule with check_canary_problem in runtime_canary_refusals_preserve_public_problems

    let forbidden = CanaryRefusal::Forbidden.metadata();
    let invalid = CanaryRefusal::Invalid.metadata();
    let closed = CanaryRefusal::Closed.metadata();
    let conflict = CanaryRefusal::Conflict.metadata();
    assert(forbidden == (403, "runtime-canary-forbidden", "Runtime canary authority is unavailable to this caller.", "runtime_canary_forbidden"));
    assert(invalid == (422, "runtime-canary-invalid", "The runtime canary request is invalid.", "runtime_canary_invalid"));
    assert(closed == (409, "runtime-canary-closed", "Fresh runtime canary admission is closed.", "runtime_canary_closed"));
    assert(conflict == (409, "runtime-canary-conflict", "The request differs from the current runtime canary authority.", "runtime_canary_conflict"));
}

}

verus! {

pub fn check_runtime_operator<T>(may_configure: bool, request: Option<T>) {
    use cma_api_rest::rest::runtime_canary::{plan_runtime_operator, CanaryRefusal};

    let ghost supplied = request;
    let result = plan_runtime_operator(may_configure, request);
    assert(!may_configure ==> result == Err(CanaryRefusal::Forbidden)); // checks runtime_operator_rule with check_runtime_operator in owner_redemption::runtime_operator_routes_check_capability_before_json
    assert(may_configure && supplied.is_none() ==> result == Err(CanaryRefusal::Invalid));
    assert(result.is_ok() <==> may_configure && supplied.is_some());
    assert(result.is_ok() ==> result.unwrap() == supplied.unwrap());

    let forbidden = plan_runtime_operator::<u64>(false, None);
    let invalid = plan_runtime_operator::<u64>(true, None);
    let request = plan_runtime_operator(true, Some(51u64));
    assert(forbidden == Err(CanaryRefusal::Forbidden) && invalid == Err(CanaryRefusal::Invalid));
    assert(request == Ok(51u64));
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

}

verus! {

pub fn check_export_continuation<T>(
    agent: T, turn: Option<u64>, after: Option<u64>, through: Option<u64>, limit: u16,
) {
    use cma_api_rest::export_continuation;
    let ghost original = agent;
    let cursor = export_continuation(agent, turn, after, through, limit);
    assert(cursor.is_some() ==> 1 <= limit <= 32
        && turn.is_some() && turn.unwrap() > 0
        && after.is_some() && through.is_some() && after.unwrap() < through.unwrap());
    assert(cursor.is_some() ==> cursor.unwrap() == (original, turn.unwrap(), after.unwrap(), through.unwrap(), limit)); // checks export_continuation_rule with check_export_continuation in privacy_export_preserves_continuation_and_byte_bound
    let accepted = export_continuation(4u8, Some(3), Some(5), Some(9), 32);
    let missing = export_continuation(4u8, Some(3), None, Some(9), 17);
    let rejected = export_continuation(4u8, Some(3), Some(5), Some(5), 17);
    assert(accepted == Some((4u8, 3u64, 5u64, 9u64, 32u16)));
    assert(missing.is_none() && rejected.is_none());
}

pub fn check_export_payload(used: usize, incoming: usize) {
    use cma_api_rest::export_payload_fits;
    let fits = export_payload_fits(used, incoming);
    assert(fits <==> used as int + incoming as int <= 1048576); // checks export_payload_rule with check_export_payload in privacy_export_preserves_continuation_and_byte_bound
    let exact = export_payload_fits(1048575, 1);
    let over = export_payload_fits(1048576, 1);
    let overflow = export_payload_fits(usize::MAX, 1);
    assert(exact && !over && !overflow);
}

}

verus! {

pub fn check_export_turn(at: &str, class: &str) {
    use cma_api_rest::{export_turn, ExportTurn::*};
    let active = export_turn(Active);
    let completed = export_turn(Completed(at));
    let failed = export_turn(Failed(at, class));
    let interrupted = export_turn(Interrupted(at));
    assert(active.0@ == "active"@ && active.1.is_none() && !active.2); // checks export_turn_rule with check_export_turn in privacy_export_record_labels_preserve_public_meaning
    assert(completed.0@ == "completed"@ && completed.1 == Some(at) && !completed.2);
    assert(interrupted.0@ == "interrupted"@ && interrupted.1 == Some(at) && !interrupted.2);
    assert(failed.0@ == "failed"@ && failed.1 == Some(at));
    assert(failed.2 <==> class@ == "conversation_output_gap"@);
    let gap = export_turn(Failed("time", "conversation_output_gap"));
    let no_gap = export_turn(Failed("time", "runtime_failed"));
    assert(gap.0@ == "failed"@ && gap.1 == Some("time") && gap.2);
    assert(no_gap.0@ == "failed"@ && no_gap.1 == Some("time") && !no_gap.2);
}

pub fn check_export_role(owner: bool) {
    use cma_api_rest::export_role;
    let role = export_role(owner);
    assert(role@ == "user"@ <==> owner); // checks export_role_rule with check_export_role in privacy_export_record_labels_preserve_public_meaning
    assert(role@ == "assistant"@ <==> !owner);
    let user = export_role(true);
    let assistant = export_role(false);
    assert(user@ == "user"@ && assistant@ == "assistant"@);
}

}

verus! {

pub fn check_recovery_request_identity(
    original: cma_api_rest::RecoveryRequestIdentity<'_>,
    stored: cma_api_rest::RecoveryRequestIdentity<'_>,
) {
    use cma_api_rest::{same_recovery_request, RecoveryRequestIdentity};
    let accepted = same_recovery_request(original, stored);
    assert(accepted <==> original.agent_id@ == stored.agent_id@
        && original.creation_key@ == stored.creation_key@
        && original.creation_fingerprint@ == stored.creation_fingerprint@
        && original.failure_seq == stored.failure_seq
        && original.requested_at@ == stored.requested_at@); // checks recovery_request_identity_rule with check_recovery_request_identity in recovery_receipts_require_every_original_request_field
    let request = RecoveryRequestIdentity {
        agent_id: "recovery-agent",
        creation_key: "fixture-creation",
        creation_fingerprint: "fixture-fingerprint",
        failure_seq: 7,
        requested_at: "2026-01-01T00:00:00Z",
    };
    let same = same_recovery_request(request, request);
    let changed_time = same_recovery_request(request, RecoveryRequestIdentity {
        requested_at: "2026-01-01T00:00:01Z",
        ..request
    });
    assert(same && !changed_time);
}

pub fn check_retired_image_edge(query: Option<&str>) {
    use cma_api_rest::retired_image_edge_probe;
    let refused = retired_image_edge_probe(query);
    assert(refused <==> query.is_some() && query.unwrap()@ == "edge"@); // checks retired_image_edge_rule with check_retired_image_edge in relocated_http_rules_preserve_boundary_values
    let exact = retired_image_edge_probe(Some("edge"));
    let absent = retired_image_edge_probe(None);
    assert(exact && !absent);
}

pub fn check_http_observation_method(method: &str) {
    use cma_api_rest::http_observation_method;
    let label = http_observation_method(method);
    assert(method@ == "GET"@ || method@ == "POST"@ || method@ == "PUT"@
        || method@ == "PATCH"@ || method@ == "DELETE"@ || method@ == "HEAD"@
        || method@ == "OPTIONS"@ ==> label@ == method@); // checks http_observation_method_rule with check_http_observation_method in relocated_http_rules_preserve_boundary_values
    let exact = http_observation_method("HEAD");
    let unclassified = http_observation_method("CONNECT");
    assert(exact@ == "HEAD"@ && unclassified@ == "OTHER"@);
}

pub fn check_retained_context_route(method: &str, route: &str) {
    use cma_api_rest::retained_context_route;
    let allowed = retained_context_route(method, route);
    assert(allowed ==> method@ == "GET"@); // checks retained_context_route_rule with check_retained_context_route in relocated_http_rules_preserve_boundary_values
    let route = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}";
    let exact = retained_context_route("GET", route);
    let wrong_method = retained_context_route("POST", route);
    assert(exact && !wrong_method);
}

pub fn check_diagnostic_correlation(first: Option<&[u8]>, second: Option<&[u8]>) {
    use cma_api_rest::diagnostic_correlation;
    let selected = diagnostic_correlation(first, second);
    assert(selected.is_some() ==> second.is_none() && selected == first); // checks diagnostic_correlation_rule with check_diagnostic_correlation in relocated_http_rules_preserve_boundary_values
    if let Some(bytes) = selected {
        assert(bytes@.len() == 32);
        assert(forall|i: int| 0 <= i < bytes@.len() ==>
            b'0' <= #[trigger] bytes@[i] <= b'9' || b'a' <= bytes@[i] <= b'f');
    }
    let input: &[u8] = &[b'a'; 32];
    let exact = diagnostic_correlation(Some(input), None);
    let absent_value = diagnostic_correlation(None, None);
    proof {
        assert(input@ =~= Seq::new(32, |_i: int| b'a'));
        assert(forall|i: int| 0 <= i < 32 ==> #[trigger] input@[i] == b'a');
    }
    assert(exact == Some(input) && absent_value.is_none());
}

}
