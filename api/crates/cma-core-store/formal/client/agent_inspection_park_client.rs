use cma_core_store::agent_inspection_park::rules::*;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use vstd::prelude::*;

verus! {

fn disabled_parking_selects_every_row(matching: bool) {
    let open = park_filter(false, matching);
    let parked = park_filter(true, true);
    let others = park_filter(true, false);
    assert(open is Unfiltered && parked is Parked && others is Others); // checks inspection_park_filter_rule with agent_inspection_park_client::disabled_parking_selects_every_row in agent_inspection_park::the_filter_selects_parked_rows_or_the_others
}

fn a_query_holds_only_the_stored_types() {
    let query = hold_query();
    assert(query.version == 1 && query.fence_type@ == "long"@ && query.released_by[0]@ == "retry"@ && query.probe_type@ == "date"@ && query.no_fence == 0); // checks inspection_park_hold_query_rule with agent_inspection_park_client::a_query_holds_only_the_stored_types in agent_inspection_park::the_filter_selects_parked_rows_or_the_others
}

fn a_readable_park_is_complete(runtime: &[u8], unnamed: &[u8])
    requires runtime@.len() == 7, unnamed@.len() == 0,
{
    let short = park_readable(ParkNumber::Int32(1), true, runtime);
    let long = park_readable(ParkNumber::Int64(1), true, runtime);
    let newer = park_readable(ParkNumber::Int64(2), true, runtime);
    let foreign = park_readable(ParkNumber::Int64(1), false, runtime);
    let unbound = park_readable(ParkNumber::Int64(1), true, unnamed);
    assert(short && long && !newer && !foreign && !unbound); // checks inspection_park_readable_rule with agent_inspection_park_client::a_readable_park_is_complete in agent_inspection_park::only_a_complete_park_is_readable
}

fn any_stored_operation_replaces_the_park() {
    let retained = park_replaced(ParkText::Absent, ParkText::Absent);
    let numbered = park_replaced(ParkText::Text("operation"), ParkText::Absent);
    let mistyped = park_replaced(ParkText::Absent, ParkText::Other);
    assert(!retained && numbered && mistyped); // checks inspection_park_kind_rule with agent_inspection_park_client::any_stored_operation_replaces_the_park in agent_inspection_park::only_a_complete_park_is_readable
}

fn only_booleans_are_flags() {
    let empty = StoredParkFlags {
        inspection_confirmed: ParkFlag::Absent,
        retry: ParkFlag::Absent,
        retry_claimed: ParkFlag::Absent,
        probe_spent: ParkFlag::Absent,
        probe_at: ParkDate::Absent,
    };
    let fresh = read_flags(&empty);
    let probing = read_flags(&StoredParkFlags { retry_claimed: ParkFlag::Value(true), probe_at: ParkDate::At, ..empty });
    let mistyped = read_flags(&StoredParkFlags { retry: ParkFlag::Other, ..empty });
    assert(fresh == Some(ParkFlags { inspection_confirmed: false, retry: false, retry_claimed: false, probe_spent: false, probe_pending: false }) && probing == Some(ParkFlags { inspection_confirmed: false, retry: false, retry_claimed: true, probe_spent: false, probe_pending: true }) && mistyped is None); // checks inspection_park_flags_rule with agent_inspection_park_client::only_booleans_are_flags in agent_inspection_park::only_a_complete_park_is_readable
}

fn only_a_settled_envelope_keeps_a_connection(named: &[u8], unnamed: &[u8])
    requires named@.len() == 12, unnamed@.len() == 0,
{
    let one = ParkNumber::Int64(1);
    let free = settled_connection_fence(Some(named), one, ParkEnvelope::Absent);
    let settled = settled_connection_fence(Some(named), one, ParkEnvelope::Document { fields: 1, fence: ParkNumber::Int32(4) });
    let working = settled_connection_fence(Some(named), one, ParkEnvelope::Document { fields: 8, fence: ParkNumber::Int64(4) });
    let unset = settled_connection_fence(Some(named), one, ParkEnvelope::Document { fields: 1, fence: ParkNumber::Int64(0) });
    let nameless = settled_connection_fence(Some(unnamed), one, ParkEnvelope::Absent);
    let undated = settled_connection_fence(Some(named), ParkNumber::Absent, ParkEnvelope::Absent);
    assert(free == Some(0i64) && settled == Some(4i64) && working is None && unset is None && nameless is None && undated is None); // checks inspection_park_connection_rule with agent_inspection_park_client::only_a_settled_envelope_keeps_a_connection in agent_inspection_park::only_a_settled_conversation_has_retained_custody
}

fn a_retained_park_has_no_operation(named: &[u8])
    requires named@.len() == 12,
{
    let marker = RetainedMarker {
        fence: ParkNumber::Absent,
        originating_fence: ParkNumber::Absent,
        generation: ParkNumber::Int64(1),
        revision: ParkNumber::Int64(0),
        epoch: ParkNumber::Int64(7),
        conversation: Some(named),
        conversation_generation: ParkNumber::Int32(0),
        settled_fence: ParkNumber::Int64(0),
    };
    let waiting = ParkFlags { inspection_confirmed: false, retry: false, retry_claimed: false, probe_spent: false, probe_pending: false };
    let complete = retained_marker_valid(&marker, &waiting);
    let fenced = retained_marker_valid(&RetainedMarker { fence: ParkNumber::Int64(3), ..marker }, &waiting);
    let narrow = retained_marker_valid(&RetainedMarker { epoch: ParkNumber::Int32(7), ..marker }, &waiting);
    let early = retained_marker_valid(&marker, &ParkFlags { inspection_confirmed: true, probe_spent: true, ..waiting });
    let consumed = retained_marker_valid(&marker, &ParkFlags { inspection_confirmed: true, retry_claimed: true, probe_spent: true, ..waiting });
    assert(complete && !fenced && !narrow && !early && consumed); // checks inspection_park_retained_rule with agent_inspection_park_client::a_retained_park_has_no_operation in agent_inspection_park::only_a_complete_park_is_readable
}

fn only_stored_steps_are_known() {
    let removal = known_step("remove_worktree");
    let settled = known_step("none");
    let unknown = known_step("remove_everything_now");
    proof {
        reveal_strlit("remove_everything_now");
        reveal_strlit("install_skill"); reveal_strlit("wait_for_workspace"); reveal_strlit("add_worktree");
        reveal_strlit("materialize_home"); reveal_strlit("open_conversation"); reveal_strlit("publish_ready");
        reveal_strlit("publish_connection"); reveal_strlit("dispatch_first_message"); reveal_strlit("fence_interaction");
        reveal_strlit("close_process"); reveal_strlit("publish_stopped"); reveal_strlit("ensure_process_closed");
        reveal_strlit("remove_home"); reveal_strlit("remove_worktree"); reveal_strlit("publish_deleted");
        reveal_strlit("restart_conversation"); reveal_strlit("restart_teardown"); reveal_strlit("none");
        assert("remove_everything_now"@[0] == 'r' && "ensure_process_closed"@[0] == 'e');
        assert("remove_everything_now"@.len() == 21);
    }
    assert(removal && settled && !unknown); // checks inspection_park_step_rule with agent_inspection_park_client::only_stored_steps_are_known in agent_inspection_park::only_a_complete_park_is_readable
}

fn a_replaced_park_is_numbered_or_an_earlier_step() {
    let numbered = ReplacedMarker {
        connection_present: false,
        id: ParkText::Text("derived"),
        derived_id: Some("derived"),
        id_is_uuid: true,
        fence: ParkNumber::Int64(3),
        operation: ParkText::Text("operation"),
        originating_fence: ParkNumber::Int64(2),
        generation: ParkNumber::Int64(1),
        step: ParkText::Absent,
        attempts: ParkNumber::Absent,
        ready_at: ParkText::Absent,
    };
    let earlier = ReplacedMarker {
        derived_id: None,
        operation: ParkText::Absent,
        originating_fence: ParkNumber::Absent,
        generation: ParkNumber::Absent,
        step: ParkText::Text("none"),
        attempts: ParkNumber::Int64(0),
        ready_at: ParkText::Text("12:00"),
        ..numbered
    };
    let exact = replaced_marker_valid(&numbered);
    let foreign = replaced_marker_valid(&ReplacedMarker { derived_id: Some("other"), ..numbered });
    let later = replaced_marker_valid(&ReplacedMarker { originating_fence: ParkNumber::Int64(4), ..numbered });
    let step = replaced_marker_valid(&earlier);
    let mixed = replaced_marker_valid(&ReplacedMarker { connection_present: true, ..earlier });
    proof {
        reveal_strlit("derived");
        reveal_strlit("other");
        assert("derived"@.len() != "other"@.len());
    }
    assert(exact && !foreign && !later && step && !mixed); // checks inspection_park_replaced_rule with agent_inspection_park_client::a_replaced_park_is_numbered_or_an_earlier_step in agent_inspection_park::only_a_complete_park_is_readable
}

fn observations_are_numbered_from_one() {
    let first = next_generation(ParkNumber::Absent);
    let next = next_generation(ParkNumber::Int64(4));
    let last = next_generation(ParkNumber::Int64(i64::MAX));
    let narrow = next_generation(ParkNumber::Int32(4));
    let invalid = next_generation(ParkNumber::Int64(0));
    assert(first == Some(1i64) && next == Some(5i64) && last is None && narrow is None && invalid is None); // checks inspection_park_generation_rule with agent_inspection_park_client::observations_are_numbered_from_one in agent_inspection_park::recovery_follows_the_progress_of_its_park
}

fn an_observation_names_its_operation(named: &[u8], unnamed: &[u8])
    requires named@.len() == 9, unnamed@.len() == 0,
{
    let exact = observation_key_accepted(named, 1, 1);
    let nameless = observation_key_accepted(unnamed, 1, 1);
    let unfenced = observation_key_accepted(named, 0, 1);
    let unnumbered = observation_key_accepted(named, 1, 0);
    assert(exact && !nameless && !unfenced && !unnumbered); // checks inspection_park_key_rule with agent_inspection_park_client::an_observation_names_its_operation in agent_inspection_park::only_a_complete_park_is_readable
}

fn a_retained_identity_names_its_conversation(named: &[u8], unnamed: &[u8])
    requires named@.len() == 12, unnamed@.len() == 0,
{
    let exact = retained_key_accepted(Some(named), ParkNumber::Int32(0), 1);
    let nameless = retained_key_accepted(Some(unnamed), ParkNumber::Int64(1), 1);
    let missing = retained_key_accepted(None, ParkNumber::Int64(1), 1);
    let negative = retained_key_accepted(Some(named), ParkNumber::Int64(-1), 1);
    let unnumbered = retained_key_accepted(Some(named), ParkNumber::Int64(1), 0);
    assert(exact && !nameless && !missing && !negative && !unnumbered); // checks inspection_park_retained_key_rule with agent_inspection_park_client::a_retained_identity_names_its_conversation in agent_inspection_park::recovery_follows_the_progress_of_its_park
}

fn recovery_follows_the_park(flags: ParkFlags)
    requires !flags.inspection_confirmed, !flags.retry, !flags.probe_pending,
{
    let held = PriorRetained { same_connection: true, same_binding: true, flags };
    let retry = ParkFlags { retry: true, probe_pending: true, ..flags };
    let none = recovery_plan(None);
    let moved = recovery_plan(Some(&PriorRetained { same_binding: false, ..held }));
    let waiting = recovery_plan(Some(&held));
    let requeued = recovery_plan(Some(&PriorRetained { flags: retry, ..held }));
    let probing = recovery_plan(Some(&PriorRetained { flags: ParkFlags { probe_pending: true, ..flags }, ..held }));
    let done = recovery_plan(Some(&PriorRetained { flags: ParkFlags { inspection_confirmed: true, ..retry }, ..held }));
    assert(none is Proceed && moved is Proceed && waiting is Hold && requeued is ConsumeRetry && probing is ConsumeProbe && done is Retire); // checks inspection_park_recovery_rule with agent_inspection_park_client::recovery_follows_the_park in agent_inspection_park::recovery_follows_the_progress_of_its_park
}

fn a_repeated_refusal_keeps_its_park() {
    let flags = ParkFlags { inspection_confirmed: false, retry: false, retry_claimed: false, probe_spent: false, probe_pending: true };
    let held = PriorRetained { same_connection: true, same_binding: true, flags };
    let first = retained_refusal(None, false, "local_capacity_refused");
    let refused = retained_refusal(None, false, "http_auth_refused");
    let repeated = retained_refusal(Some(&held), true, "deadline");
    let failed = retained_refusal(Some(&PriorRetained { flags: ParkFlags { retry_claimed: true, ..flags }, ..held }), true, "deadline");
    proof {
        reveal_strlit("http_auth_refused");
        reveal_strlit("deadline");
        reveal_strlit("local_capacity_refused");
        reveal_strlit("transport_unavailable");
        assert("http_auth_refused"@.len() == 17);
    }
    assert(first == (RefusalPlan::Park { probe_spent: false, probe: true }) && refused == (RefusalPlan::Park { probe_spent: false, probe: false }) && repeated is Replay && failed == (RefusalPlan::Park { probe_spent: true, probe: false })); // checks inspection_park_refusal_rule with agent_inspection_park_client::a_repeated_refusal_keeps_its_park in agent_inspection_park::a_repeated_refusal_keeps_its_retained_park
}

fn a_numbered_park_probes_once() {
    let flags = ParkFlags { inspection_confirmed: false, retry: false, retry_claimed: false, probe_spent: true, probe_pending: false };
    let prior = PriorNumbered { same_report: false, same_effect: true, flags };
    let first = numbered_refusal(None, "transport_unavailable");
    let full = numbered_refusal(None, "local_capacity_refused");
    let repeated = numbered_refusal(Some(&PriorNumbered { same_report: true, ..prior }), "deadline");
    let spent = numbered_refusal(Some(&prior), "deadline");
    let successor = numbered_refusal(Some(&PriorNumbered { same_effect: false, ..prior }), "deadline");
    proof {
        reveal_strlit("local_capacity_refused");
        reveal_strlit("deadline");
        reveal_strlit("transport_unavailable");
        assert("local_capacity_refused"@.len() == 22);
    }
    assert(first == (RefusalPlan::Park { probe_spent: false, probe: true }) && full == (RefusalPlan::Park { probe_spent: false, probe: false }) && repeated is Replay && spent == (RefusalPlan::Park { probe_spent: true, probe: false }) && successor == (RefusalPlan::Park { probe_spent: false, probe: true })); // checks inspection_park_numbered_refusal_rule with agent_inspection_park_client::a_numbered_park_probes_once in agent_inspection_park::a_numbered_park_schedules_one_probe
}

fn a_claim_reads_only_a_numbered_park() {
    let numbered = claim_reads_park(true, true, true, ParkText::Text("operation"));
    let disabled = claim_reads_park(false, true, true, ParkText::Text("operation"));
    let unclaimed = claim_reads_park(true, true, false, ParkText::Text("operation"));
    let retained = claim_reads_park(true, true, true, ParkText::Absent);
    assert(numbered && !disabled && !unclaimed && !retained); // checks inspection_park_claim_read_rule with agent_inspection_park_client::a_claim_reads_only_a_numbered_park in agent_inspection_park::a_claim_consumes_only_its_own_park
}

// A park of the operation that the incumbent holds under fence 3.
fn parked<'a>() -> (marker: ClaimMarker<'a>)
    ensures marker == (ClaimMarker { version: Some(1), inspection_confirmed: None, id_present: true, operation: Some("operation"),
        fence: Some(3), originating_fence: Some(2), same_binding: true, retry: None, probe_at_ms: Some(50) }),
{
    ClaimMarker { version: Some(1), inspection_confirmed: None, id_present: true, operation: Some("operation"),
        fence: Some(3), originating_fence: Some(2), same_binding: true, retry: None, probe_at_ms: Some(50) }
}

spec fn holds(lease: &ActiveOpLease, fence: u64) -> bool {
    let facts = lease_facts(lease);
    facts.0 == "operation"@ && facts.2 == fence && facts.3 == Some(2u64) && facts.6 == 900
}

fn a_successor_continues_the_same_operation(held: &ActiveOpLease, next: &ActiveOpLease, stop: &ActiveOpLease)
    requires holds(held, 3), holds(next, 4), holds(stop, 4),
        lease_facts(held).1 is StartAgent, lease_facts(next).1 is StartAgent, lease_facts(stop).1 is StopAgent,
{
    let marker = parked();
    let exact = claim_continues(&marker, held, next);
    let changed = claim_continues(&marker, held, stop);
    let stale = claim_continues(&ClaimMarker { fence: Some(2), ..marker }, held, next);
    let confirmed = claim_continues(&ClaimMarker { inspection_confirmed: Some(true), ..marker }, held, next);
    let moved = claim_continues(&ClaimMarker { same_binding: false, ..marker }, held, next);
    assert(exact && !changed && !stale && !confirmed && !moved); // checks inspection_park_claimed_rule with agent_inspection_park_client::a_successor_continues_the_same_operation in agent_inspection_park::a_claim_consumes_only_its_own_park
}

fn only_a_newer_fence_consumes_the_park(held: &ActiveOpLease, next: &ActiveOpLease, stop: &ActiveOpLease)
    requires holds(held, 3), holds(next, 4), holds(stop, 3),
        lease_facts(held).1 is StartAgent, lease_facts(next).1 is StartAgent, lease_facts(stop).1 is StopAgent,
{
    let marker = parked();
    let probe = claim_plan(&marker, held, next);
    let retry = claim_plan(&ClaimMarker { retry: Some(true), ..marker }, held, next);
    let waiting = claim_plan(&ClaimMarker { probe_at_ms: None, ..marker }, held, next);
    let replayed = claim_plan(&marker, held, held);
    let cleanup = claim_plan(&marker, stop, stop);
    assert(probe == (ClaimPlan::Probe { at_ms: 50 }) && retry is Retry && waiting is Hold && replayed is Proceed && cleanup is Hold); // checks inspection_park_claim_rule with agent_inspection_park_client::only_a_newer_fence_consumes_the_park in agent_inspection_park::a_claim_consumes_only_its_own_park
}

fn a_probe_needs_a_known_time() {
    let due = probe_due(50, Some(50));
    let early = probe_due(50, Some(49));
    let unknown = probe_due(50, None);
    assert(due && !early && !unknown); // checks inspection_park_probe_rule with agent_inspection_park_client::a_probe_needs_a_known_time in agent_inspection_park::a_claim_consumes_only_its_own_park
}

fn only_the_lease_owner_records_a_park(lease: &ActiveOpLease)
    requires holds(lease, 3), lease_facts(lease).4 == "worker"@,
{
    proof {
        reveal_strlit("operation"); reveal_strlit(""); reveal_strlit("worker"); reveal_strlit("other-worker");
        reveal_strlit("agent"); reveal_strlit("other-agent");
        assert("operation"@.len() == 9 && "worker"@.len() == 6 && "other-worker"@.len() == 12);
        assert("agent"@.len() == 5 && "other-agent"@.len() == 11);
    }
    let owner = owner_holds_operation("agent", "agent", "worker", lease);
    let foreign = owner_holds_operation("agent", "other-agent", "worker", lease);
    let displaced = owner_holds_operation("agent", "agent", "other-worker", lease);
    assert(owner && !foreign && !displaced); // checks inspection_park_owner_rule with agent_inspection_park_client::only_the_lease_owner_records_a_park in agent_inspection_park::only_the_lease_owner_may_park
}

fn only_the_executing_owner_confirms(lease: &ActiveOpLease)
    requires holds(lease, 3), lease_facts(lease).4 == "worker"@,
{
    proof {
        reveal_strlit("operation"); reveal_strlit(""); reveal_strlit("worker"); reveal_strlit("other-worker");
        assert("operation"@.len() == 9 && "worker"@.len() == 6 && "other-worker"@.len() == 12);
    }
    let owner = confirmation_admitted("agent", Some(&ConfirmOwner { agent: "agent", instance: "worker" }), lease);
    let displaced = confirmation_admitted("agent", Some(&ConfirmOwner { agent: "agent", instance: "other-worker" }), lease);
    let absent = confirmation_admitted("agent", None, lease);
    assert(owner && !displaced && !absent); // checks inspection_confirm_owner_rule with agent_inspection_park_client::only_the_executing_owner_confirms in agent_inspection_park::a_confirmation_needs_its_own_claim
}

fn cleanup_may_confirm_after_its_deadline(start: &ActiveOpLease, stop: &ActiveOpLease)
    requires holds(start, 2), holds(stop, 3), lease_facts(start).1 is StartAgent, lease_facts(stop).1 is StopAgent,
{
    let first = confirmation_query(start);
    let cleanup = confirmation_query(stop);
    assert(first == (ConfirmQuery { before_deadline: true, origin_stored: false }) && cleanup == (ConfirmQuery { before_deadline: false, origin_stored: true })); // checks inspection_confirm_query_rule with agent_inspection_park_client::cleanup_may_confirm_after_its_deadline in agent_inspection_park::a_confirmation_needs_its_own_claim
}

fn a_null_proof_needs_no_confirmation() {
    let unused = confirmation_proof(StoredProof::Null, false);
    let consumed = confirmation_proof(StoredProof::Document { id: true, binding: true }, true);
    let partial = confirmation_proof(StoredProof::Document { id: true, binding: false }, true);
    let removed = confirmation_proof(StoredProof::Document { id: true, binding: true }, false);
    let unknown = confirmation_proof(StoredProof::Other, true);
    assert(unused is Settled && consumed is Confirm && partial is Conflict && removed is Conflict && unknown is Conflict); // checks inspection_confirm_proof_rule with agent_inspection_park_client::a_null_proof_needs_no_confirmation in agent_inspection_park::a_confirmation_needs_its_own_claim
}

fn only_the_consumed_park_is_confirmed(lease: &ActiveOpLease)
    requires holds(lease, 3),
{
    let marker = ConfirmMarker { proof_id: "park", id: Some("park"), same_runtime: true, same_binding: true, retry_claimed: Some(true),
        operation: Some("operation"), fence: Some(3), originating_fence: Some(2), inspection_confirmed: None };
    let exact = confirmation_plan(&marker, lease);
    let settled = confirmation_plan(&ConfirmMarker { inspection_confirmed: Some(true), ..marker }, lease);
    let waiting = confirmation_plan(&ConfirmMarker { retry_claimed: None, ..marker }, lease);
    let moved = confirmation_plan(&ConfirmMarker { same_runtime: false, inspection_confirmed: Some(true), ..marker }, lease);
    let stale = confirmation_plan(&ConfirmMarker { fence: Some(2), ..marker }, lease);
    assert(exact is Confirm && settled is Settled && waiting is Conflict && moved is Conflict && stale is Conflict); // checks inspection_confirm_marker_rule with agent_inspection_park_client::only_the_consumed_park_is_confirmed in agent_inspection_park::a_confirmation_needs_its_own_claim
}

}
