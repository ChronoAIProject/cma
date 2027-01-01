//! Record Workspace preparation evidence under its validated work authority.

use layer2_core::sandbox::{
    store::{ClaimedWork, WorkAuthority},
    Workspace, WorkspacePrepareObservation,
};
use layer3_adapter::workspace_prepare_observation::Observation;

use super::observation_rules::{
    first_workspace_observation_parent, workspace_observation_write, WorkspaceObservationWrite,
};

// formal: blocked — Write the first or terminal sample from the first matching Workspace authority with a captured parent. | Tokio task-local WorkAuthority and legacy Workspace observation writer | workspace_observation_write selects the write and first_workspace_observation_parent selects the exact authority. | workspace_observations::records_the_first_matching_parent_in_the_authority_chain
pub fn record_prepare_failure(
    workspace: &mut Workspace,
    observation: Option<Observation>,
    enabled: bool,
    retryable: bool,
) {
    let Some(observation) = observation else {
        return;
    };
    let terminal = match workspace_observation_write(enabled, retryable) {
        WorkspaceObservationWrite::Disabled => return,
        WorkspaceObservationWrite::FirstFailure => false,
        WorkspaceObservationWrite::TerminalFailure => true,
    };
    // The settlement transaction fences both this claim and its captured parent.
    let Ok(authorities) = WorkAuthority::current() else {
        return;
    };
    let evidence: Vec<_> = authorities
        .iter()
        .map(|authority| {
            let id = match authority.claimed() {
                ClaimedWork::Workspace(row) => Some(row.id.as_str()),
                ClaimedWork::Sandbox(_) => None,
            };
            (id, authority.parent().is_some())
        })
        .collect();
    let Some(index) = first_workspace_observation_parent(&evidence, workspace.id.as_str()) else {
        return;
    };
    let sample = WorkspacePrepareObservation::new(
        observation,
        workspace.work.attempts,
        authorities[index]
            .parent()
            .and_then(|parent| parent.runtime.as_ref()),
    );
    workspace.record_prepare_observation(sample, terminal);
}
