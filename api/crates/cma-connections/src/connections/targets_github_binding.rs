use layer1_public::rest::repository_connection_facts::{GitHubBindingFacts, GitHubBindingState};
use layer2_core::sandbox::{Agent, Sandbox, SandboxCredentialState, SandboxStatus};

use crate::github::GITHUB_SERVICE;

// formal: open — The runtime generation and scope rule is checked. layer2_core Sandbox validation and credential reach methods supply eligibility and rotation facts for the report. | binding_requires_delivery_for_the_current_scope_generation
pub(super) fn binding(agent: &Agent, sandbox: &Sandbox) -> GitHubBindingFacts {
    let credential = &sandbox.credential;
    let runtime_matches = sandbox.runtime.as_ref().is_some_and(|runtime| {
        crate::rules::binding_runtime_matches(
            runtime.provision_generation,
            agent.conversation.runtime_generation,
            credential
                .service_scope
                .as_ref()
                .map(|scope| scope.runtime == *runtime),
        )
    });
    if !runtime_matches || sandbox.in_flight_operation().is_some() || sandbox.validate().is_err() {
        return GitHubBindingFacts::default();
    }
    project_binding(
        credential,
        sandbox.status == SandboxStatus::Active,
        sandbox.status == SandboxStatus::Active
            && (sandbox.needs_service_access_credential() || credential.pending.is_some()),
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
    let scope_matches = selection.matches_scope(&credential.effective_reaches());

    let scope_revision = credential
        .service_scope
        .as_ref()
        .map_or(0, |scope| scope.revision);
    let floor = credential.service_access_generation_floor();
    // The scope revision reserves a generation fence before delivery. A
    // reservation or a still-delivered key below that fence cannot prove the choice.
    let confirmed = credential
        .current
        .as_ref()
        .filter(|current| {
            crate::rules::delivered_generation(
                active,
                credential.delivered,
                credential.pending.is_some(),
                current.generation,
                floor,
                credential.key_generation,
            )
        })
        .map(|current| current.generation);
    use crate::rules::BindingProgress;
    match crate::rules::binding_progress(
        scope_matches,
        &selection.connection_id,
        confirmed,
        scope_revision,
        rotation_scheduled,
    ) {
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
