use layer1_public::rest::repository_connection_facts::{GitHubBindingFacts, GitHubBindingState};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxCredentialState, SandboxStatus, SandboxWorkStep,
};

use crate::trigger::GITHUB_SERVICE;

pub(super) fn binding(agent: &Agent, sandbox: &Sandbox) -> GitHubBindingFacts {
    let credential = &sandbox.credential;
    let runtime_matches = sandbox.runtime.as_ref().is_some_and(|runtime| {
        runtime.provision_generation.is_some()
            && agent.conversation.runtime_generation == runtime.provision_generation
            && credential
                .service_scope
                .as_ref()
                .is_none_or(|scope| scope.runtime == *runtime)
    });
    let rotating = matches!(
        sandbox.work.step,
        SandboxWorkStep::WaitForCredentialRotation
            | SandboxWorkStep::MintRotatedCredential
            | SandboxWorkStep::DeliverRotatedCredential
            | SandboxWorkStep::RevokeRotatedCredential
            | SandboxWorkStep::FinishCredentialRotation
    );
    if !runtime_matches || sandbox.lifecycle.operation.is_some() || sandbox.validate().is_err() {
        return GitHubBindingFacts::default();
    }
    project_binding(
        credential,
        sandbox.status == SandboxStatus::Active,
        rotating,
    )
}

fn project_binding(
    credential: &SandboxCredentialState,
    active: bool,
    rotation_scheduled: bool,
) -> GitHubBindingFacts {
    if !credential.source.is_managed() || !credential.validate() {
        return GitHubBindingFacts::default();
    }
    let Some(selection) = credential
        .selected_connection()
        .filter(|selection| selection.service.as_str() == GITHUB_SERVICE)
    else {
        return GitHubBindingFacts {
            state: GitHubBindingState::Unselected,
            ..Default::default()
        };
    };
    if !selection.matches_scope(&credential.effective_reaches()) {
        return GitHubBindingFacts::default();
    }

    let scope_revision = credential
        .service_scope
        .as_ref()
        .map_or(0, |scope| scope.revision);
    let floor = credential.service_access_generation_floor();
    // The scope revision reserves a generation fence before delivery. A
    // reservation or a still-delivered key below that fence cannot prove the choice.
    if let Some(current) = credential.current.as_ref().filter(|current| {
        active
            && credential.delivered
            && credential.pending.is_none()
            && current.generation > floor
            && current.generation == credential.key_generation
    }) {
        return GitHubBindingFacts {
            state: GitHubBindingState::Applied,
            applied_connection_id: Some(selection.connection_id.clone()),
            scope_revision: Some(scope_revision),
            credential_generation: Some(current.generation),
            ..Default::default()
        };
    }
    if scope_revision > 0 && rotation_scheduled {
        return GitHubBindingFacts {
            state: GitHubBindingState::Applying,
            pending_connection_id: Some(selection.connection_id.clone()),
            scope_revision: Some(scope_revision),
            ..Default::default()
        };
    }
    GitHubBindingFacts::default()
}

#[cfg(test)]
#[path = "targets_github_binding_tests.rs"]
mod tests;
