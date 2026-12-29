use cma_gateway::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

#[path = "response_cases.rs"]
mod response;

verus! {

pub fn check_delegated_method(method: &str) {
    let value = delegated_admission::delegated_verb(method);
    assert((value is Get) == (method@ == "GET"@) && (value is Post) == (method@ == "POST"@)
        && (value is Put) == (method@ == "PUT"@) && (value is Delete) == (method@ == "DELETE"@)); // checks delegated_verb_rule with check_delegated_method in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_target_component(source: &[u8], part: &[u8])
    requires source.len() == 3, source@[1] == b'a', part.len() == 1, part@[0] == b'a',
{
    let actual = delegated_admission::match_target_component(source, 1, part);
    proof {
        assert(forall |i: int| 0 <= i < part.len() ==> delegated_admission::component_byte_matches(source@, 1, part@, i)) by {
            assert(delegated_admission::component_byte_matches(source@, 1, part@, 0));
        };
        assert(delegated_admission::matching_component(source@, 1, part@));
    }
    assert(actual == Some(2usize)); // checks target_component_rule with check_target_component in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_delegated_path(target: &str, parts: &[&str], end: usize)
    requires parts.len() > 0, end < target.spec_bytes().len(),
        forall |length: nat| length <= parts.len()
            ==> delegated_admission::reflected_path_prefix(target.spec_bytes(), parts@, length) is Some,
        delegated_admission::reflected_path_prefix(target.spec_bytes(), parts@, parts.len() as nat) == Some(end as int),
{
    let accepted = delegated_admission::projected_path_matches(target, parts);
    assert(accepted == (target.spec_bytes()[end as int] == b'?')); // checks delegated_path_projection_rule with check_delegated_path in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_delegated_segments(parts: &[&str]) {
    let accepted = delegated_admission::canonical_parts(parts);
    let ghost valid = forall |i: int| 1 <= i < parts.len() ==> canonical_route_segment_rule((#[trigger] parts@[i]).spec_bytes(), true);
    assert(accepted == valid); // checks canonical_parts_rule with check_delegated_segments in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_graphic_key(key: Option<&str>) {
    let actual = delegated_admission::graphic_key(key);
    let ghost good = match key {
        None => false,
        Some(text) => {
            let bytes = text.spec_bytes();
            1 <= bytes.len() <= 256 && forall |i: int| 0 <= i < bytes.len() ==> 33 <= #[trigger] bytes[i] <= 126
        },
    };
    assert(actual == good); // checks graphic_key_rule with check_graphic_key in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_delegated_limit(target: &str) {
    let actual = delegated_admission::delegated_target_text(target);
    let ghost bytes = target.spec_bytes();
    let ghost permitted = bytes.len() <= 4096 && !target_text::has_control(target@)
        && forall |i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != b'#' && bytes[i] != 92;
    assert(actual == permitted); // checks delegated_target_text_rule with check_delegated_limit in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_delegated_request(target: &str, parts: &[&str], key: Option<&str>) {
    use cma_gateway::delegated_admission::{delegated_admission, HttpVerb};
    let accepted = delegated_admission(HttpVerb::Post, target, parts, key);
    let ghost valid_path = delegated_admission::delegated_target_text_rule(target, true)
        && delegated_admission::delegated_path_projection_rule(target, parts@, true)
        && delegated_admission::canonical_parts_rule(parts@, true)
        && delegated_routes::delegated_route_rule(parts@, false, true, false, false, true);
    assert(accepted == (valid_path && delegated_admission::graphic_key_rule(key, true))); // checks delegated_admission_rule with check_delegated_request in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_delegated_owner(target: &str, parts: &[&str], organization: bool) {
    use cma_gateway::delegated_admission::{delegated_owner, HttpVerb};
    let accepted = delegated_owner(HttpVerb::Post, organization, target, parts);
    let ghost permitted = !organization || (delegated_admission::delegated_path_projection_rule(target, parts@, true)
        && personal_creation_route_rule(parts@, false));
    assert(accepted == permitted); // checks delegated_owner_rule with check_delegated_owner in delegated_organization_creation_refuses_only_personal_creation_paths
}

pub fn check_reservation(current: usize, amount: usize, limit: usize) {
    let result = next_reservation(current, amount, limit);
    let ghost total = current as int + amount as int;
    assert(match result { Some(n) => n as int == total && total <= limit, None => total > limit }); // checks reservation_fits with check_reservation in activity_queue_refuses_over_budget_and_drains_in_admission_order
}

pub fn check_serialized_count(current: usize, written: usize) {
    let result = count_serialized_bytes(current, written);
    let ghost total = current as int + written as int;
    assert(result as int == if total > usize::MAX { usize::MAX as int } else { total }); // checks sized_record_bytes with check_serialized_count in activity_queue_refuses_over_budget_and_drains_in_admission_order
}

pub fn check_retry(delay_ms: u64) {
    let result = next_retry_ms(delay_ms);
    assert(result == if delay_ms < 2_500 { delay_ms * 2 } else { 5_000 }); // checks next_retry_schedule with check_retry in activity_worker_retries_the_original_batch
}

pub fn check_sampling(enabled: bool, read: bool, status: u16, actor: bool, action: bool, route: bool) {
    let result = sampling_applies(enabled, read, status, actor, action, route);
    assert(result == (enabled && read && status == 200 && actor && action && route)); // checks request_is_sampled with check_sampling in operational_read_sampling_uses_exact_routes_status_and_uuid_residue
}

pub fn check_residue(identity: u128) {
    let result = sampled_identity(identity);
    assert(result == (identity % 16 == 0)); // checks one_in_sixteen with check_residue in operational_read_sampling_uses_exact_routes_status_and_uuid_residue
}

pub fn check_cleanup_gate(executing: bool, closed: bool, claim: bool) {
    let gate = cleanup_gate(executing, closed, claim);
    let ghost expected = if executing {
        CleanupGate::Refused
    } else if closed && !claim {
        CleanupGate::CheckLegacyMutation
    } else {
        CleanupGate::Proceed
    };
    assert(gate == expected); // checks cleanup_gate_rule with check_cleanup_gate in cleanup::cleanup_marker_preserves_admitted_work_and_refuses_new_work
}

pub fn check_operation(previous: Option<u64>, next: u64) {
    let result = is_new_operation(previous, next);
    assert(result == match previous { Some(number) => next != number, None => true }); // checks new_operation_rule with check_operation in cleanup::cleanup_allows_owner_log_only_for_new_control_on_original_active_turn
}

pub fn check_sequence_lookup(previous: &[u64], sequence: u64) {
    let found = contains_sequence(previous, sequence);
    assert(found == (exists |i: int| 0 <= i < previous.len() && previous@[i] == sequence)); // checks queued_sequence with check_sequence_lookup in cleanup::cleanup_marker_preserves_admitted_work_and_refuses_new_work
}

pub fn check_queued(previous: &[u64], next: &[u64]) {
    let retained = retains_queued_inputs(previous, next);
    assert(retained == (forall |i: int| 0 <= i < next.len() ==> (#[trigger] next@[i] == next@[i] && queued_sequence(previous@, next@[i])))); // checks queued_input_already_admitted with check_queued in cleanup::cleanup_marker_preserves_admitted_work_and_refuses_new_work
}

pub fn check_legacy_cleanup(
    operation: Option<NewOperation>, active: Option<u64>, keeps_queue: bool,
    first: bool, starts: bool, owner: bool,
) {
    let actual = cleanup_allows_legacy(operation, active, keeps_queue, first, starts, owner);
    let ghost ordinary = keeps_queue && !first && !starts;
    let ghost expected = match operation {
        None => ordinary && !owner,
        Some(op) => ordinary && !op.sends_message && (!owner || active == Some(op.turn_sequence)),
    };
    assert(actual == expected); // checks legacy_cleanup_compatible with check_legacy_cleanup in cleanup::cleanup_allows_owner_log_only_for_new_control_on_original_active_turn
}

pub fn check_binding_level_text(value: &str) {
    let result = level(value);
    let ghost bytes = value.spec_bytes();
    assert(result == (bytes.len() == 2 && bytes[0] == b'l' && b'1' <= bytes[1] <= b'5')); // checks binding_level_text_rule with check_binding_level_text in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_control_scalar(value: &str) {
    let observed = target_text::contains_control(value);
    let ghost clean = forall |i: int| 0 <= i < value@.len() ==> {
        let scalar = (#[trigger] value@[i]) as u32;
        scalar >= 32 && (scalar < 127 || scalar >= 160)
    };
    assert(observed == !clean); // checks control_text_rule with check_control_scalar in public_gateway_identifiers_keep_distinct_wire_rules
}

pub fn check_edge_space(value: &str) {
    let observed = target_text::has_no_edge_space(value);
    let ghost padded = value@.len() > 0 && (value@[0].is_whitespace() || value@.last().is_whitespace());
    assert(observed == !padded); // checks unpadded_text_rule with check_edge_space in public_gateway_identifiers_keep_distinct_wire_rules
}

pub fn check_exact_target_id(value: &str, limit: usize) {
    let observed = target_text::valid_id(value, limit);
    let ghost clean = forall |i: int| 0 <= i < value@.len() ==> {
        let scalar = (#[trigger] value@[i]) as u32;
        scalar >= 32 && (scalar < 127 || scalar >= 160)
    };
    let ghost padded = value@.len() > 0 && (value@[0].is_whitespace() || value@.last().is_whitespace());
    let ghost allowed = clean && !padded && value@ != "."@ && value@ != ".."@ && 1 <= value.spec_bytes().len() <= limit;
    assert(observed == allowed); // checks exact_target_id_rule with check_exact_target_id in public_gateway_identifiers_keep_distinct_wire_rules
}

pub fn check_connection_reference(value: &str) {
    let observed = target_text::connection_reference(value, 503u16);
    let ghost clean = forall |i: int| 0 <= i < value@.len() ==> {
        let scalar = (#[trigger] value@[i]) as u32;
        scalar >= 32 && (scalar < 127 || scalar >= 160)
    };
    let ghost allowed = clean && value@ != "."@ && value@ != ".."@ && 1 <= value.spec_bytes().len() <= 4096;
    assert((allowed && observed is Ok) || (!allowed && observed == Err(503u16))); // checks connection_reference_rule with check_connection_reference in public_gateway_identifiers_keep_distinct_wire_rules
}

pub fn check_level(level: &[u8]) {
    let result = binding_level(level);
    assert(result == (level.len() == 2 && level@[0] == b'l' && b'1' <= level@[1] <= b'5')); // checks binding_level_rule with check_level in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_identifier(length: usize, limit: usize, unpadded: bool, dot: bool, control: bool) {
    let valid = target_id(length, limit, unpadded, dot, control);
    assert(valid == (1 <= length <= limit && unpadded && !dot && !control)); // checks target_id_rule with check_identifier in public_gateway_identifiers_keep_distinct_wire_rules
}

pub fn check_binding(
    wanted: ChannelIdentity<'_>, actual: ChannelIdentity<'_>, record: &str,
    size: usize, version: u64, sources: usize, level: bool,
) {
    let allowed = channel_binding_matches(wanted, actual, record, size, version, sources, level);
    let ghost same_ref = match wanted.connection_ref {
        None => actual.connection_ref.is_none(),
        Some(pin) => match actual.connection_ref {
            Some(seen) => pin@ == seen@,
            None => false,
        },
    };
    let ghost expected = wanted.owner@ == actual.owner@ && wanted.owner_kind@ == actual.owner_kind@
        && wanted.record_id@ == actual.record_id@ && wanted.record_id@ == record@
        && wanted.provider@ == actual.provider@ && same_ref
        && (wanted.connection_ref.is_some() || sources == 1)
        && version > 0 && 1 <= size <= 512 && level;
    assert(allowed == expected); // checks channel_binding_rule with check_binding in observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
}

pub fn check_creation_owner(post: bool, organization: bool, route: bool) {
    let allowed = creation_owner_allowed(post, organization, route);
    assert(allowed == (!organization || !post || !route)); // checks creation_owner_rule with check_creation_owner in delegated_organization_creation_refuses_only_personal_creation_paths
}

pub fn check_delegated_key(read: bool, route: bool, key: bool, size: usize, graphic: bool) {
    let allowed = delegated_request_allowed(read, route, key, size, graphic);
    assert(allowed == (route && (read || key && graphic && size > 0 && size < 257))); // checks delegated_request_rule with check_delegated_key in delegated_mutation_requires_graphic_key_and_exact_local_route
}

pub fn check_terminal_continuation(status: Option<&str>) {
    let result = continuation_status(status);
    let ghost expected = match status {
        Some(tag) => {
            if tag@ == "completed"@ || tag@ == "failed"@ || tag@ == "incomplete"@ {
                ContinuationStatus::Deliver
            } else if tag@ == "queued"@ || tag@ == "in_progress"@ {
                ContinuationStatus::Poll
            } else {
                ContinuationStatus::Unavailable
            }
        }
        None => ContinuationStatus::Unavailable,
    };
    assert(result == expected); // checks continuation_status_rule with check_terminal_continuation in continuation_status_distinguishes_delivery_poll_and_refusal
}

pub fn check_personal_creation_route(parts: &[&str]) {
    let result = personal_creation_route(parts);
    let ghost common = parts.len() >= 4 && parts@[0]@ == ""@ && parts@[1]@ == "api"@ && parts@[2]@ == "v1"@;
    let ghost kind = parts@[3]@;
    let ghost personal = kind == "sandboxes"@ || kind == "agent-profiles"@
        || kind == "workspace-profiles"@ || kind == "sandbox-profiles"@ || kind == "event-worker-profiles"@;
    let ghost expected = common && (parts.len() == 4 && personal
        || parts.len() == 7 && kind == "marketplace"@ && parts@[6]@ == "fork"@);
    assert(result == expected); // checks personal_creation_route_rule with check_personal_creation_route in delegated_organization_creation_refuses_only_personal_creation_paths
}

}

verus! {

pub fn check_deletion(status: u16, protocol: bool) {
    let result = deletion_disposition(status, protocol);
    let ghost expected = if status == 401 || status == 403 {
        DeleteDisposition::Forbidden
    } else if status == 409 {
        DeleteDisposition::Conflict
    } else if protocol && (status == 200 || status == 204 || status == 404) {
        DeleteDisposition::Deleted
    } else {
        DeleteDisposition::Unavailable
    };
    assert(result == expected); // checks deletion_rule with check_deletion in gateway_delete_preserves_protocol_and_status_precedence
}

pub fn check_effect_custody(identity: bool, work: bool, wall: bool, monotonic: bool) {
    let result = effect_is_current(identity, work, wall, monotonic);
    assert(result == (identity && work && wall && monotonic)); // checks effect_custody_rule with check_effect_custody in observed_binding::effect_reservation_requires_exact_work_and_a_live_deadline
}

pub fn check_effect_protocol(protocol: Option<u8>) {
    let result = effect_protocol(protocol);
    assert(result == match protocol { Some(0) => ReservationProtocol::Legacy, Some(1) => ReservationProtocol::Bounded, _ => ReservationProtocol::Conflict }); // checks effect_protocol_rule with check_effect_protocol in observed_binding::effect_reservation_requires_exact_work_and_a_live_deadline
}

pub fn check_marker_presence(markers: &[bool]) {
    let blocked = retains_channel_storage(markers);
    assert(blocked == !(forall |i: int| 0 <= i < markers.len() ==> !markers@[i])); // checks marker_presence_rule with check_marker_presence in channel_retention_uses_historical_bson_presence_and_exact_filter
}

pub fn check_canonical_segment(bytes: &[u8]) {
    let allowed = canonical_route_segment(bytes);
    let ghost valid = forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes@[i];
        48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
    };
    assert(allowed == (bytes.len() != 0 && valid)); // checks canonical_route_segment_rule with check_canonical_segment in delegated_mutation_requires_graphic_key_and_exact_local_route
}

}

verus! {

pub fn check_audit_principal(caller: Option<&str>, principal: &str) {
    let status = audit_admission::audit_principal_status(caller, principal);
    let ghost authorized = match caller { Some(actor) => actor@ == principal@, None => false };
    assert(status == if authorized { 204u16 } else { 403u16 }); // checks audit_principal_rule with check_audit_principal in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_request_id() {
    let accepted = audit_admission::audit_request_id_matches("original", Some("original"));
    let rewritten = audit_admission::audit_request_id_matches("original", Some("changed"));
    let missing = audit_admission::audit_request_id_matches("original", None);
    proof { reveal_strlit("original"); reveal_strlit("changed"); }
    assert(accepted && !rewritten && !missing); // checks audit_request_id_rule with check_audit_request_id in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_lookup(principal: &str) {
    let absent = audit_admission::audit_lookup_status(principal, Ok(None));
    let own = audit_admission::audit_lookup_status(principal, Ok(Some(Some(principal))));
    let unknown = audit_admission::audit_lookup_status(principal, Ok(Some(None)));
    let failed = audit_admission::audit_lookup_status(principal, Err(()));
    assert(absent == 204 && own == 204 && unknown == 409 && failed == 503); // checks audit_lookup_rule with check_audit_lookup in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_reserve_method(route: &str) {
    let head = audit_admission::audit_reserve_allowed("HEAD", route);
    let trace = audit_admission::audit_reserve_allowed("TRACE", route);
    proof { reveal_strlit("HEAD"); reveal_strlit("TRACE"); }
    assert(head == safe_audit_route_rule(route, true) && !trace); // checks audit_reserve_rule with check_audit_reserve_method in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_subject(value: &str) {
    let accepted = audit_admission::audit_subject_valid(value);
    let ghost in_bounds = 1 <= value.spec_bytes().len() <= 256;
    assert(accepted == (in_bounds && target_text::unpadded(value@) && !target_text::has_control(value@))); // checks audit_subject_rule with check_audit_subject in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_bind_replay(retained: audit_admission::BindIdentity, incoming: audit_admission::BindIdentity) {
    let ghost expected = retained.subject@ == incoming.subject@
        && audit::same_audit_field(retained.owner, incoming.owner)
        && audit::same_audit_field(retained.channel, incoming.channel)
        && audit::same_audit_field(retained.credential_kind, incoming.credential_kind)
        && audit::same_audit_field(retained.actor_scope, incoming.actor_scope);
    let actual = audit_admission::audit_bind_replay_matches(retained, incoming);
    assert(actual == expected); // checks audit_bind_replay_rule with check_audit_bind_replay in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_finish_admission() {
    let absent = audit_admission::audit_finish_status(false, 100);
    let invalid = audit_admission::audit_finish_status(true, 100);
    let valid = audit_admission::audit_finish_status(true, 101);
    assert(absent == 404 && invalid == 400 && valid == 204); // checks audit_finish_admission_rule with check_audit_finish_admission in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_finish_replay(same_outcome: bool, stored: Option<&str>, expected: &str) {
    let actual = audit_admission::audit_finish_replay_matches(same_outcome, stored, expected);
    let ghost status_matches = match stored { Some(text) => text@ == expected@, None => false };
    assert(actual == (same_outcome && status_matches)); // checks audit_finish_replay_rule with check_audit_finish_replay in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_owner_key(subject: &str)
    requires audit_admission::audit_subject_rule(subject, true),
{
    use cma_gateway::audit_admission::{audit_identity_tags, AuditClient, AuditCredential};
    let actual = audit_identity_tags(subject, None, false, AuditClient::Sdk, AuditCredential::OwnerKey);
    assert(actual is Some && actual->Some_0.channel@ == "sdk"@ && actual->Some_0.credential@ == "agent_key"@
        && actual->Some_0.scope@ == "personal"@); // checks audit_identity_tags_rule with check_audit_owner_key in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_status(status: u16) {
    let accepted = audit_status_allowed(status);
    assert(accepted == (status == 101 || 200 <= status <= 599)); // checks audit_status_rule with check_audit_status in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_field(seen: Option<&str>, writer: &str) {
    let accepted = cma_gateway::audit::field_matches(seen, Some(writer));
    let known_absence = cma_gateway::audit::field_matches(None, None);
    let unexpected_presence = cma_gateway::audit::field_matches(Some(writer), None);
    let ghost exact_writer = match seen { Some(subject) => subject@ == writer@, None => false };
    assert(accepted == exact_writer && known_absence && !unexpected_presence); // checks same_audit_field with check_audit_field in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_replay() {
    use cma_gateway::audit::replay_fields_match;
    let expected = [Some("POST"), Some("/v1")];
    let exact = replay_fields_match(&[Some("POST"), Some("/v1")], &expected);
    let wrong_route = replay_fields_match(&[Some("POST"), Some("/v2")], &expected);
    let wrong_method = replay_fields_match(&[Some("GET"), Some("/v1")], &expected);
    let missing = replay_fields_match(&[Some("POST")], &expected);
    assert(exact && !wrong_route && !wrong_method && !missing); // checks audit_replay_fields with check_audit_replay in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_replay_disposition(exact: bool) {
    let outcome = cma_gateway::audit::replay_status_code(exact);
    assert(outcome == if exact { 204u16 } else { 409u16 }); // checks replay_disposition_rule with check_replay_disposition in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_scope(org: bool, owner: Option<bool>, web: bool, session: bool) {
    let allowed = cma_gateway::audit::identity_scope_allowed(org, owner, web, session);
    let ghost expected = match owner { Some(good) => good && org, None => !org } && web == session;
    assert(allowed == expected); // checks audit_identity_scope with check_audit_scope in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_bind_action(actor: Option<&str>, pending: bool) {
    use cma_gateway::audit::{bind_action, BindAction};
    let action = bind_action(actor, pending);
    let ghost agrees = match actor {
        Some(original) => match action { BindAction::Replay(seen) => seen@ == original@, _ => false },
        None => (action is Identify) == pending && (action is Conflict) == !pending,
    };
    assert(agrees); // checks audit_bind_action with check_bind_action in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_safe_audit_route(route: &str) {
    let actual = safe_route(route);
    let ghost bytes = route.spec_bytes();
    let ghost permitted = route@ == "unknown"@ || 1 <= bytes.len() <= 256 && bytes[0] == b'/'
        && forall |i: int| 0 <= i < bytes.len() ==> audit_route_byte(bytes[i]);
    assert(actual == permitted); // checks safe_audit_route_rule with check_safe_audit_route in audit_writer_requires_exact_writer_and_safe_route
}

pub fn check_audit_route(unknown: bool, route: &[u8]) {
    let accepted = audit_route_allowed(unknown, route);
    let ghost expected = unknown || route@[0] == b'/' && 1 <= route.len() <= 256 && forall |i: int|
        0 <= i < route.len() ==> audit_route_byte(route@[i]);
    assert(accepted == expected); // checks audit_route_rule with check_audit_route in audit_writer_requires_exact_writer_and_safe_route
}

}

verus! {

pub fn check_delegated_route(method_get: bool, method_post: bool, method_put: bool, method_delete: bool) {
    use cma_gateway::delegated_routes::delegated_route;
    let sandbox = delegated_route(&["", "api", "v1", "sandboxes", "sbx_fixture", "pause"],
        method_get, method_post, method_put, method_delete);
    let event_worker = delegated_route(&["", "api", "v1", "event-worker-profiles", "evp_fixture", "revisions"],
        method_get, method_post, method_put, method_delete);
    let control = delegated_route(&["", "api", "v2", "agents", "agt_fixture", "responses", "res_fixture", "controls"],
        method_get, method_post, method_put, method_delete);
    let ghost expected = sandbox == method_post && !event_worker && control == (method_get || method_post);
    assert(expected); // checks delegated_route_rule with check_delegated_route in delegated_routes_keep_version_and_method_boundaries
}

}

verus! {

pub fn check_ordinary_record() {
    let ordinary = retirement::ordinary_without_receipt(false);
    let orphan = retirement::ordinary_without_receipt(true);
    assert(ordinary == Ok(()) && orphan == Err(())); // checks unsealed_record_rule with check_ordinary_record in legacy_finalization::corrupt_or_unsealed_retirement_never_becomes_an_ordinary_sandbox
}

pub fn check_retirement_identity(identity: retirement::RetirementIdentity) {
    let ghost same = identity.version == 1 && identity.allocation@ == identity.history_allocation@
        && identity.sandbox@ == identity.history_sandbox@
        && identity.created_at@ == identity.history_created_at@;
    let verified = retirement::retirement_identity_matches(identity);
    assert(verified == same); // checks retirement_identity_rule with check_retirement_identity in legacy_finalization::historical_receipt_round_trip_retains_canonical_digests
}

pub fn check_retired_state() {
    let accepted = retirement::retirement_state_matches(retirement::RetiredState {
        status: Some("retired"), record_retired_at: Some("today"), receipt_retired_at: "today",
        sealed_at: "today", purge_scheduled: false, runtime_attached: false, home_attached: false,
        work_step: Some("none"), work_lease_present: false, credential_current: false,
        credential_pending: false, has_revoke_debt: false,
    });
    let refused = retirement::retirement_state_matches(retirement::RetiredState {
        status: Some("retired"), record_retired_at: Some("today"), receipt_retired_at: "today",
        sealed_at: "today", purge_scheduled: false, runtime_attached: false, home_attached: false,
        work_step: Some("none"), work_lease_present: true, credential_current: false,
        credential_pending: false, has_revoke_debt: false,
    });
    assert(accepted && !refused); // checks retirement_state_rule with check_retired_state in legacy_finalization::retirement_receipt_rejects_changed_digests_and_live_work
}

pub fn check_retirement_digest(value: &str) {
    let accepted = retirement::lowercase_digest(value);
    let ghost bytes = value.spec_bytes();
    let ghost good = bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len()
        ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102;
    assert(accepted == good); // checks retirement_digest_rule with check_retirement_digest in legacy_finalization::retirement_receipt_rejects_changed_digests_and_live_work
}

pub fn check_cleanup_operation() {
    let retained = cleanup_mutation::new_cleanup_operation(Some(2), Some(cleanup_mutation::CleanupOperation {
        intent: cleanup_mutation::CleanupIntent::Control, sequence: 2, turn: 1,
    }));
    let send = cleanup_mutation::new_cleanup_operation(Some(2), Some(cleanup_mutation::CleanupOperation {
        intent: cleanup_mutation::CleanupIntent::SendMessage, sequence: 3, turn: 5,
    }));
    assert(retained is None && send is Some && send->Some_0.sends_message
        && send->Some_0.turn_sequence == 5); // checks cleanup_operation_rule with check_cleanup_operation in cleanup::cleanup_allows_owner_log_only_for_new_control_on_original_active_turn
}

pub fn check_cleanup_mutation() {
    let control = cleanup_mutation::cleanup_mutation_allowed(cleanup_mutation::CleanupMutation {
        previous_operation: None,
        next_operation: Some(cleanup_mutation::CleanupOperation {
            intent: cleanup_mutation::CleanupIntent::Control, sequence: 2, turn: 1,
        }),
        active_turn: Some(1), previous_queue: &[], next_queue: &[], had_first_message: false,
        has_first_message: false, logs_turn_start: false, logs_owner_message: true,
    });
    let send = cleanup_mutation::cleanup_mutation_allowed(cleanup_mutation::CleanupMutation {
        previous_operation: None,
        next_operation: Some(cleanup_mutation::CleanupOperation {
            intent: cleanup_mutation::CleanupIntent::SendMessage, sequence: 2, turn: 1,
        }),
        active_turn: Some(1), previous_queue: &[], next_queue: &[], had_first_message: false,
        has_first_message: false, logs_turn_start: false, logs_owner_message: false,
    });
    assert(control && !send); // checks cleanup_mutation_rule with check_cleanup_mutation in cleanup::cleanup_allows_owner_log_only_for_new_control_on_original_active_turn
}

pub fn check_key_custody() {
    use cma_gateway::transport::key_custody_allowed;
    // Use explicit observations to witness the exact owner and route-key distinction.
    let personal = key_custody_allowed(cma_gateway::transport::KeyPolicy {
        owner_matches: true, scope: "proxy read", all_services: false, all_nodes: false,
        auto_connected_services: false, exact_node_ids: true, purpose: "general", scheduled_write: false,
        bindings: 0, route_key: true, services: 0, nodes: 0, platform: Some("generic"),
    });
    let foreign = key_custody_allowed(cma_gateway::transport::KeyPolicy {
        owner_matches: false, scope: "proxy read", all_services: false, all_nodes: false,
        auto_connected_services: false, exact_node_ids: true, purpose: "general", scheduled_write: false,
        bindings: 0, route_key: true, services: 0, nodes: 0, platform: Some("generic"),
    });
    let route_grants = key_custody_allowed(cma_gateway::transport::KeyPolicy {
        owner_matches: true, scope: "proxy read", all_services: false, all_nodes: false,
        auto_connected_services: false, exact_node_ids: true, purpose: "general", scheduled_write: false,
        bindings: 0, route_key: true, services: 1, nodes: 0, platform: Some("generic"),
    });
    assert(personal && !foreign && !route_grants); // checks key_custody_rule with check_key_custody in observed_binding::provider_key_observation_requires_exact_owner_and_route_custody
}

pub fn check_key_generation(generation: u64, current: u64) {
    let accepted = cma_gateway::transport::key_generation_allowed(generation, current);
    assert(accepted == !(generation == 0 || current < generation)); // checks retained_key_generation with check_key_generation in observed_binding::provider_key_observation_requires_exact_owner_and_route_custody
}

pub fn check_key_role(label: &str) {
    use cma_gateway::transport::{key_role, KeyRole};
    let role = key_role(label);
    let ghost expected = if label@ == "agent"@ { Some(KeyRole::Agent) } else if label@ == "route"@ { Some(KeyRole::Route) } else { None };
    assert(role == expected); // checks key_role_rule with check_key_role in observed_binding::provider_key_observation_requires_exact_owner_and_route_custody
}

pub fn check_connection_response() {
    use cma_gateway::transport::connection_response;
    let denied = connection_response(403, false);
    let missing = connection_response(404, false);
    let unsupported = connection_response(204, false);
    let empty = connection_response(204, true);
    let conflict = connection_response(409, false);
    let decode = connection_response(200, true);
    assert(denied is Forbidden && missing is Missing && unsupported is Unsupported && empty is Empty && conflict is Conflict && decode is Decode); // checks connection_response_rule with check_connection_response in connection_requests_preserve_status_and_protocol_precedence
}

pub fn check_gateway_protocol_header() {
    use cma_gateway::transport::gateway_protocol_header;
    let present = gateway_protocol_header(Some(&[b'1']));
    let absent = gateway_protocol_header(None);
    let leading = gateway_protocol_header(Some(&[b'0', b'1']));
    let trailing = gateway_protocol_header(Some(&[b'1', b'1']));
    assert(present && !absent && !leading && !trailing); // checks gateway_protocol_header_rule with check_gateway_protocol_header in gateway_delete_preserves_protocol_and_status_precedence
}

pub fn check_provider_bot(expected: &str, owner: &str, bot: &str, seen: &str, active: bool, platform: &str) {
    let result = cma_gateway::transport::provider_bot_matches(expected, owner, bot, seen, active, platform);
    let ghost match_ = expected@ == bot@ && owner@ == seen@ && active
        && (platform@ == "telegram"@ || platform@ == "telegram-new"@);
    assert(result == match_); // checks provider_bot_rule with check_provider_bot in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_provider_route(expected: &str, observed: Option<&str>, platform: &str, holds: bool, scope: &str, default: bool) {
    let result = cma_gateway::transport::exact_provider_route(expected, observed, platform, holds, scope, default);
    let ghost bot = match observed { Some(seen) => seen@ == expected@, None => false };
    let ghost expected = bot && default && holds && scope@ == "*"@ && (platform@ == "telegram"@ || platform@ == "telegram-new"@);
    assert(result == expected); // checks exact_route_rule with check_provider_route in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_observed_bot(value: &cma_gateway::provider_observation::ChannelBot, bot: &str, owner: &str) {
    let actual = cma_gateway::provider_observation::matches_bot(value, bot, owner);
    let ghost expected = value.id@ == bot@ && value.user_id@ == owner@
        && value.is_active && (value.platform@ == "telegram"@ || value.platform@ == "telegram-new"@);
    assert(actual == expected); // checks observed_bot_rule with check_observed_bot in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_observed_route(value: &cma_gateway::provider_observation::Route, expected: &str, keys: &[String]) {
    let actual = cma_gateway::provider_observation::matches_route(value, expected, keys);
    let ghost id_agrees = match &value.channel_bot_id { Some(bot) => bot@ == expected@, None => false };
    let ghost key_held = exists |i: int| 0 <= i < keys.len() && keys@[i]@ == value.agent_api_key_id@;
    let ghost allowed = id_agrees && key_held && value.default_agent
        && value.platform_conversation_id@ == "*"@
        && (value.platform@ == "telegram"@ || value.platform@ == "telegram-new"@);
    assert(actual == allowed); // checks observed_route_rule with check_observed_route in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_held_keys(keys: &[String], requested: &str) {
    let accepted = cma_gateway::provider_observation::holds_key(keys, requested);
    let ghost found = exists |i: int| 0 <= i < keys.len() && keys@[i]@ == requested@;
    assert(accepted == found); // checks held_key with check_held_keys in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_active_route_exists(rows: &[cma_gateway::provider_observation::Route], bot: &str) {
    let actual = cma_gateway::provider_observation::has_active_route(rows, bot);
    let ghost occupied = exists |i: int| 0 <= i < rows.len() && rows@[i].is_active
        && rows@[i].channel_bot_id is Some && rows@[i].channel_bot_id->Some_0@ == bot@;
    assert(actual == occupied); // checks active_route_exists_rule with check_active_route_exists in observed_binding::route_creation_refuses_active_same_bot_before_posting
}

pub fn check_route_key_update(rows: &[cma_gateway::provider_observation::Route], held: &[String])
    requires
        rows.len() == 2,
        rows@[0].id@ != "retained"@,
        rows@[1].id@ == "retained"@,
        rows@[1].channel_bot_id is Some,
        rows@[1].channel_bot_id->Some_0@ != "bot"@,
{
    let actual = cma_gateway::provider_observation::route_key_update(rows, "retained", "bot", held);
    assert(actual is Conflict); // checks route_key_update_rule with check_route_key_update in observed_binding::route_custody::route_key_update_requires_the_exact_current_row
}

pub fn check_route_key_in_use(rows: &[cma_gateway::provider_observation::Route], key: &str) {
    let actual = cma_gateway::provider_observation::route_key_in_use(rows, key);
    let ghost cleared = forall |i: int| 0 <= i < rows.len() ==> rows@[i].agent_api_key_id@ != key@;
    assert(actual == !cleared); // checks route_key_in_use_rule with check_route_key_in_use in observed_binding::route_custody::key_revocation_refuses_a_reference_on_an_inactive_route
}

pub fn check_active_route_order(rows: &[cma_gateway::provider_observation::Route], keys: &[String])
    requires
        rows.len() == 2,
        rows@[0].id@ == "retained"@,
        rows@[0].channel_bot_id is Some,
        rows@[0].channel_bot_id->Some_0@ == "bot"@,
        rows@[0].platform@ == "telegram"@,
        rows@[0].default_agent,
        rows@[0].platform_conversation_id@ == "*"@,
        !rows@[0].is_active,
        keys.len() == 1,
        keys@[0]@ == rows@[0].agent_api_key_id@,
        rows@[1].id@ != "retained"@,
        keys@[0]@ == rows@[1].agent_api_key_id@,
{
    let result = cma_gateway::provider_observation::active_route(rows, "retained", "bot", keys);
    assert(result is Inactive); // checks active_route_rule with check_active_route_order in observed_binding::active_route_reports_the_first_retained_or_foreign_refusal
}

pub fn check_route_deletion_order(rows: &[cma_gateway::provider_observation::Route], keys: &[String])
    requires
        rows.len() == 2,
        keys.len() == 1,
        forall |i: int| 0 <= i < rows.len() ==> {
            &&& rows@[i].channel_bot_id is Some
            &&& rows@[i].channel_bot_id->Some_0@ == "bot"@
            &&& rows@[i].platform@ == "telegram"@
            &&& rows@[i].default_agent
            &&& rows@[i].platform_conversation_id@ == "*"@
            &&& keys@[0]@ == rows@[i].agent_api_key_id@
        },
{
    let result = cma_gateway::provider_observation::route_deletion_plan(rows, "bot", keys);
    reveal_with_fuel(cma_gateway::provider_observation::held_route_indices, 3);
    assert(result is Some && result->Some_0@ == seq![0usize, 1usize]); // checks route_deletion_rule with check_route_deletion_order in observed_binding::route_deletion_checks_all_held_rows_before_sending_in_provider_order
}

pub fn check_inventory(total: u64, count: usize) {
    let result = cma_gateway::transport::inventory_complete(total, count);
    assert(result == (total <= 1000 && total as int == count as int)); // checks inventory_rule with check_inventory in observed_binding::provider_observations_require_exact_bot_route_and_inventory
}

pub fn check_connection_inventory_budget() {
    use cma_gateway::transport::connection_inventory_fits;
    let full = connection_inventory_fits(999, 1);
    let too_many = connection_inventory_fits(999, 2);
    let empty_page = connection_inventory_fits(1_000, 0);
    let overflow = connection_inventory_fits(usize::MAX, 1);
    assert(full && !too_many && empty_page && !overflow); // checks connection_inventory_budget_rule with check_connection_inventory_budget in connection_inventory::connection_inventory_budgets_all_rows_before_validating_the_page
}

pub fn check_key_expiry_fraction(bytes: &[u8]) {
    let actual = cma_gateway::transport::whole_second_fraction(bytes);
    let ghost all_zero = forall |i: int| 0 <= i < bytes.len()
        && cma_gateway::transport::decimal_prefix(bytes@, i)
        && b'0' <= #[trigger] bytes@[i] <= b'9' ==> bytes@[i] == b'0';
    assert(actual == all_zero); // checks expires_at_fraction_rule with check_key_expiry_fraction in observed_binding::provider_key_expiry_rejects_fractional_changes_before_bson_rounding

}

}

verus! {

pub fn check_binding_index(identity: bool, revision: u64, generation: u64, stored_revision: Option<i64>, stored_generation: Option<i64>, pending: bool, stored_pending: Option<bool>) {
    use cma_gateway::binding_index::{check_index, IndexCheck};
    let result = check_index(identity, revision, generation, stored_revision, stored_generation, pending, stored_pending);
    let ghost legitimate_revision = match stored_revision { Some(n) => n as int == revision as int, None => false };
    let ghost legitimate_generation = match stored_generation { Some(n) => n as int == generation as int, None => false };
    let ghost range = identity && (revision > i64::MAX || legitimate_revision && generation > i64::MAX);
    let ghost valid = identity && legitimate_revision && legitimate_generation && stored_pending == Some(pending);
    let ghost expected = if range { IndexCheck::VersionOutOfRange } else if valid { IndexCheck::Match } else { IndexCheck::Mismatch };
    assert(result == expected); // checks index_check_rule with check_binding_index in binding_documents::binding_document_preserves_typed_bson_and_refusal_priority
}

}
