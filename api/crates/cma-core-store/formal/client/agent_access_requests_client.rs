use cma_core_store::agent_access_requests::phase::{
    decision_is_valid, evidence_is_valid, AgentAccessPhase, DecisionKind, PhaseEvidence,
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

}
