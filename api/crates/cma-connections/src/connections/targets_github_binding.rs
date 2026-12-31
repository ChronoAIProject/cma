use cma_sandbox_domain::status::SandboxStatus;

use layer1_public::rest::repository_connection_facts::{GitHubBindingFacts, GitHubBindingState};

#[cfg(test)]
use crate::github::GITHUB_SERVICE;
use crate::rules::{
    observed_repository_binding, BindingCandidate, BindingProgress, RepositoryBindingObservations,
    ACTIVE_SANDBOX_TARGET_TAG,
};
use crate::{ConnectionBindingSelection, ConnectionCredentialKind};

const _: () = assert!(SandboxStatus::Active as u8 == ACTIVE_SANDBOX_TARGET_TAG);

// formal: core — Borrow the selection, supply active Sandbox status, and render the verified binding result. | rules::observed_repository_binding
pub(super) fn binding(
    agent_runtime_generation: Option<u64>,
    status: SandboxStatus,
    source: ConnectionCredentialKind,
    observed: &RepositoryBindingObservations,
    selection: Option<&ConnectionBindingSelection>,
) -> GitHubBindingFacts {
    let progress = observed_repository_binding(
        observed,
        agent_runtime_generation,
        status as u8,
        source,
        selection.map(|selection| BindingCandidate {
            service: selection.service.as_str(),
            connection: &selection.connection_id,
            in_scope: selection.in_scope,
            revision: selection.revision,
        }),
    );
    match progress {
        BindingProgress::Applied {
            connection,
            revision,
            generation,
        } => GitHubBindingFacts {
            state: GitHubBindingState::Applied,
            applied_connection_id: Some(connection.to_owned()),
            scope_revision: Some(revision),
            credential_generation: Some(generation),
            ..Default::default()
        },
        BindingProgress::Unselected => GitHubBindingFacts {
            state: GitHubBindingState::Unselected,
            ..Default::default()
        },
        BindingProgress::Applying {
            connection,
            revision,
        } => GitHubBindingFacts {
            state: GitHubBindingState::Applying,
            pending_connection_id: Some(connection.to_owned()),
            scope_revision: Some(revision),
            ..Default::default()
        },
        BindingProgress::Unknown => GitHubBindingFacts::default(),
    }
}

#[cfg(test)]
#[path = "targets_github_binding_tests.rs"]
mod tests;
