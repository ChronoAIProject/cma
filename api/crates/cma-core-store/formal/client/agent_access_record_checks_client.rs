use cma_core_store::agent_access_requests::{record_checks::*, AgentAccessPhase};
use vstd::prelude::*;

verus! {

pub fn check_request_envelope() {
    proof {
        reveal_strlit("request");
        reveal_strlit("foreign");
    }
    let correct = envelope_matches(Some("request"), "request");
    let foreign = envelope_matches(Some("foreign"), "request");
    let missing = envelope_matches(None, "request");
    assert(correct && !foreign && !missing); // checks request_envelope_identity with agent_access_record_checks_client::check_request_envelope in agent_access_worker::access_request_envelope_requires_the_exact_stored_identity
}

pub fn check_connection_binding() {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("foreign");
    }
    let absent = binding_matches("sandbox", None, false, None);
    let intended = binding_matches("sandbox", Some(4), true, Some(("sandbox", 4)));
    let other_parent = binding_matches("sandbox", Some(4), true, Some(("foreign", 4)));
    let wrong_revision = binding_matches("sandbox", Some(5), true, Some(("sandbox", 4)));
    let no_connection = binding_matches("sandbox", Some(4), false, Some(("sandbox", 4)));
    assert(absent && intended && !other_parent && !wrong_revision && !no_connection); // checks connection_binding_identity with agent_access_record_checks_client::check_connection_binding in agent_access_worker::access_request_connection_binding_requires_exact_parent_and_scope
}


pub fn check_runtime_custody() {
    use AgentAccessPhase::*;
    let hot = HotRuntimeEvidence {
        next_authority: 2, provision_generation: Some(3),
        delivered_runtime_matches_or_absent: true,
    };
    let hot_grant = runtime_custody_is_valid(Updating, Some(0), false, false, true, Some(hot));
    let lost_hot_grant = runtime_custody_is_valid(Updating, Some(0), false, false, true, None);
    let revived = runtime_custody_is_valid(Failed, Some(1), true, true, true, None);
    let zero_fence = runtime_custody_is_valid(Failed, Some(0), true, true, true, None);
    let no_revive = runtime_custody_is_valid(Failed, Some(1), true, false, true, None);
    assert(hot_grant && !lost_hot_grant && revived && !zero_fence && !no_revive); // checks runtime_custody_matches with agent_access_record_checks_client::check_runtime_custody in agent_access_worker::access_request_runtime_custody_requires_exact_hot_or_cold_evidence
}


pub fn check_stored_identity() {
    let same = stored_identity_is_valid("id", "id", None);
    let self_retry = stored_identity_is_valid("id", "id", Some("id"));
    let earlier = stored_identity_is_valid("id", "id", Some("prior"));
    assert(same && !self_retry && earlier); // checks stored_identity_matches with agent_access_record_checks_client::check_stored_identity in agent_access_worker::access_request_header_rejects_missing_or_foreign_evidence
}

pub fn check_header_evidence() {
    proof {
        reveal_strlit("created");
        reveal_strlit("updated");
        reveal_strlit("");
    }
    let identity = HeaderIdentity {
        body_digest: "digest", expected_digest: "digest",
        agent: "agent", creation_agent: "agent",
        sandbox: "sandbox", creation_sandbox: "sandbox",
    };
    let valid = header_evidence_is_valid(identity, &[b'a'], ("created", "updated"));
    let empty = header_evidence_is_valid(identity, &[], ("created", "updated"));
    let undated = header_evidence_is_valid(identity, &[b'a'], ("created", ""));
    assert(valid && !empty && !undated); // checks header_evidence_matches with agent_access_record_checks_client::check_header_evidence in agent_access_worker::access_request_header_rejects_missing_or_foreign_evidence
}

pub fn check_delivered_runtime() {
    let legacy = delivered_runtime_is_valid(None, false);
    let absent = delivered_runtime_is_valid(Some(8), false);
    let zero = delivered_runtime_is_valid(Some(0), true);
    let current = delivered_runtime_is_valid(Some(8), true);
    assert(legacy && !absent && !zero && current); // checks delivered_runtime_matches with agent_access_record_checks_client::check_delivered_runtime in agent_access_worker::access_request_header_rejects_missing_or_foreign_evidence
}

pub fn check_notification_phase() {
    let ready = notification_is_valid_for_phase(AgentAccessPhase::Notifying, true);
    let early = notification_is_valid_for_phase(AgentAccessPhase::Updating, true);
    let cold = notification_is_valid_for_phase(AgentAccessPhase::Notifying, false);
    assert(ready && !early && !cold); // checks delivered_notification_phase with agent_access_record_checks_client::check_notification_phase in agent_access_worker::access_request_notification_keeps_history_and_phase
}

pub fn check_retained_progress() {
    let observed = ProgressMatches {
        renewed_from: true,
        sandbox_operation_fence: true,
        delivered_conversation_generation: true,
        notification_intent: None,
        hot_update: Some(true),
        pause_operation_id: None,
        grant_generation_floor: Some(true),
        revive_operation_id: None,
        delivered_credential: None,
        delivered_runtime: None,
        notification_command_id: None,
    };
    let advances = retains_progress(observed);
    let erased = retains_progress(ProgressMatches {hot_update: Some(false), ..observed});
    let changed = retains_progress(ProgressMatches {sandbox_operation_fence: false, ..observed});
    assert(advances && !erased && !changed); // checks retained_progress_matches with agent_access_record_checks_client::check_retained_progress in agent_access_worker::access_request_latches_earlier_progress
}

pub fn check_approved_value() {
    let approved = require_approved(Some(12u8), 6u8);
    let conflict = require_approved(None::<u8>, 6u8);
    assert(approved == Ok(12) && conflict == Err(6)); // checks approved_value_matches with agent_access_record_checks_client::check_approved_value in agent_access_worker::access_request_approval_scope_controls_serialization
}

pub fn check_additive_scope() {
    let default = is_additive_scope(None::<u8>);
    let replace = is_additive_scope(Some(0u8));
    assert(default && !replace); // checks additive_scope_matches with agent_access_record_checks_client::check_additive_scope in agent_access_worker::access_request_approval_scope_controls_serialization
}

pub fn check_notification_retry() {
    let original = notification_retry_suffix(None);
    let first = notification_retry_suffix(Some(0));
    let third = notification_retry_suffix(Some(3));
    assert(original.is_none() && first.is_none() && third == Some(3)); // checks notification_retry_matches with agent_access_record_checks_client::check_notification_retry in agent_access_worker::notification_payload_retains_its_message_key_and_dispatch
}

pub fn check_notification_dispatch() {
    let new_message = notification_uses_steer(None);
    let active_turn = notification_uses_steer(Some(4));
    let zero = notification_uses_steer(Some(0));
    assert(!new_message && active_turn && zero); // checks notification_dispatch_matches with agent_access_record_checks_client::check_notification_dispatch in agent_access_worker::notification_payload_retains_its_message_key_and_dispatch
}

pub fn check_record_revision() {
    let initial = record_revision_is_valid(1);
    let absent = record_revision_is_valid(0);
    assert(initial && !absent); // checks record_revision_matches with agent_access_record_checks_client::check_record_revision in agent_access_worker::access_request_header_rejects_missing_or_foreign_evidence
}

}
