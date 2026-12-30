use cma_core_store::agent_access_requests::phase::{
    decision_is_valid, delivered_generation, evidence_is_valid, notification_history_is_valid,
    record_lease_is_valid, AgentAccessPhase, DecisionKind, LeaseObservation, PhaseEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_terminal_phase() {
    let denied = AgentAccessPhase::Denied.terminal();
    let notifying = AgentAccessPhase::Notifying.terminal();
    assert(denied && !notifying); // checks phase_terminal with agent_access_requests_client::check_terminal_phase in agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
}

pub fn check_applying_phase() {
    let waiting = AgentAccessPhase::WaitingQuiet.applying();
    let connecting = AgentAccessPhase::Connecting.applying();
    assert(waiting && !connecting); // checks phase_applying with agent_access_requests_client::check_applying_phase in agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
}

pub fn connection_services_require_approval_and_stop_at_finality(phase: AgentAccessPhase) {
    use AgentAccessPhase::*;
    let connecting = Connecting.allows_connection_service_read();
    let updating = Updating.allows_connection_service_read();
    let pending = Pending.allows_connection_service_read();
    let succeeded = Succeeded.allows_connection_service_read();
    let denied = Denied.allows_connection_service_read();
    let failed = Failed.allows_connection_service_read();
    assert(connecting && updating && !pending && !succeeded && !denied && !failed); // checks connection_services_visible with agent_access_requests_client::connection_services_require_approval_and_stop_at_finality in agent_access_worker::connection_service_reads_stop_before_approval_and_after_finality
    let visible = phase.allows_connection_service_read();
    assert(visible <==> !(phase is Pending || phase is Succeeded || phase is Denied || phase is Failed));
}

pub fn check_phase_status() {
    let statuses = [10u8, 20, 30, 40, 50, 60];
    let accepted = AgentAccessPhase::Connecting.select_status(statuses);
    let applying = AgentAccessPhase::Notifying.select_status(statuses);
    let denied = AgentAccessPhase::Denied.select_status(statuses);
    assert((accepted, applying, denied) == (20, 30, 50)); // checks phase_status with agent_access_requests_client::check_phase_status in agent_access_requests::access_request_phases_keep_their_stored_tags_and_public_status
}


pub fn check_decision_phase() {
    use AgentAccessPhase::*;
    let awaiting_owner = decision_is_valid(Pending, DecisionKind::None, false);
    let stray_denial = decision_is_valid(Pending, DecisionKind::Denied, false);
    let recorded_denial = decision_is_valid(Denied, DecisionKind::Denied, false);
    let missing_timestamp = decision_is_valid(Connecting, DecisionKind::Approved, false);
    let recorded_approval = decision_is_valid(Connecting, DecisionKind::Approved, true);
    assert(awaiting_owner && !stray_denial && recorded_denial); // checks decision_fits_phase as phase_decision with agent_access_requests_client::check_decision_phase in agent_access_requests::access_request_document_refuses_inconsistent_phase_evidence
    assert(recorded_approval && !missing_timestamp);
}

pub fn check_phase_evidence() {
    let partial = PhaseEvidence {
        hot_update: true, pause: false, grant: true, revive: false,
        credential: true, runtime: true, notification: false,
    };
    let delivering = evidence_is_valid(AgentAccessPhase::Notifying, partial);
    let premature_success = evidence_is_valid(AgentAccessPhase::Succeeded, partial);
    let succeeded = evidence_is_valid(
        AgentAccessPhase::Succeeded, PhaseEvidence { notification: true, ..partial },
    );
    assert(delivering && !premature_success && succeeded); // checks evidence_fits_phase as phase_evidence with agent_access_requests_client::check_phase_evidence in agent_access_requests::access_request_document_refuses_inconsistent_phase_evidence
}


pub fn check_delivered_generation() {
    let explicit = delivered_generation(Some(8), Some(4));
    let historical = delivered_generation(None, Some(4));
    let missing = delivered_generation(None, None);
    assert(explicit == Some(8) && historical == Some(4) && missing.is_none()); // checks delivered_generation_matches as phase_generation with agent_access_requests_client::check_delivered_generation in agent_access_requests::access_request_progress_keeps_legacy_generation_and_existing_evidence
}


pub fn check_notification_history() {
    let complete = notification_history_is_valid(64, i64::MAX as u64, Some(1), 64);
    let too_many_attempts = notification_history_is_valid(65, 1, None, 0);
    let extra_command = notification_history_is_valid(0, 1, None, 1);
    let invalid_turn = notification_history_is_valid(1, 1, Some(0), 0);
    assert(complete && !too_many_attempts && !extra_command && !invalid_turn); // checks notification_history_fits as phase_notification with agent_access_requests_client::check_notification_history in agent_access_requests::access_request_document_enforces_notification_attempt_and_sequence_bounds
}


pub fn check_record_lease() {
    use AgentAccessPhase::*;
    proof {
        reveal_strlit("request");
        reveal_strlit("token");
        reveal_strlit("worker");
        reveal_strlit("other");
    }
    let lease = LeaseObservation { request_id: "request", token: "token", holder: "worker", expires_at: 1 };
    let current = record_lease_is_valid("request", Connecting, Some(lease));
    let foreign = record_lease_is_valid("other", Connecting, Some(lease));
    let terminal = record_lease_is_valid("request", Failed, Some(lease));
    let empty = record_lease_is_valid("request", Failed, None);
    let expired = record_lease_is_valid("request", Connecting, Some(
        LeaseObservation { expires_at: 0, ..lease }
    ));
    assert(current && !foreign && !terminal && empty && !expired); // checks record_lease_fits as phase_lease with agent_access_requests_client::check_record_lease in agent_access_requests::access_request_document_requires_exact_nonterminal_worker_custody
}

}
