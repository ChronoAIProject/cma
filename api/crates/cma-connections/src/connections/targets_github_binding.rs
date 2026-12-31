use layer1_public::rest::repository_connection_facts::{GitHubBindingFacts, GitHubBindingState};
use layer2_core::sandbox::{Sandbox, SandboxCredentialState, SandboxStatus};

use crate::connections::prerequisite::credential_kind;
#[cfg(test)]
use crate::github::GITHUB_SERVICE;
use crate::rules::{self, BindingProgress, BindingSandbox, BindingSelection};

// formal: blocked — layer2_core Sandbox validation and operation lookup supply the runtime and eligibility observations for the verified binding projection. | binding_requires_delivery_for_the_current_scope_generation
pub(super) fn binding(
    agent_runtime_generation: Option<u64>,
    sandbox: &Sandbox,
) -> GitHubBindingFacts {
    let credential = &sandbox.credential;
    let runtime_matches = sandbox.runtime.as_ref().is_some_and(|runtime| {
        crate::rules::binding_runtime_matches(
            runtime.provision_generation,
            agent_runtime_generation,
            credential
                .service_scope
                .as_ref()
                .map(|scope| scope.runtime == *runtime),
        )
    });
    let operation_in_flight = runtime_matches && sandbox.in_flight_operation().is_some();
    let valid = runtime_matches && !operation_in_flight && sandbox.validate().is_ok();
    let active = valid && sandbox.status == SandboxStatus::Active;
    project_binding(
        credential,
        BindingSandbox {
            runtime_matches,
            operation_in_flight,
            valid,
        },
        active,
        active && (sandbox.needs_service_access_credential() || credential.pending.is_some()),
    )
}

// formal: core — Check the managed credential, original selected service, scope and confirmed generation before projecting the exact binding state. | rules::repository_binding
fn project_binding(
    credential: &SandboxCredentialState,
    sandbox: BindingSandbox,
    active: bool,
    rotation_scheduled: bool,
) -> GitHubBindingFacts {
    let managed = rules::connection_credential_is_managed(credential_kind(&credential.source));
    let credential_valid = sandbox.valid && managed && credential.validate();
    let selection = rules::github_binding_selection(
        credential_valid,
        credential
            .selected_connection()
            .map(|selection| (selection.service.as_str(), selection)),
    );
    let selected = selection.map(|selection| {
        let in_scope = selection.matches_scope(&credential.effective_reaches());
        let revision = credential
            .service_scope
            .as_ref()
            .map_or(0, |scope| scope.revision);
        let floor = credential.service_access_generation_floor();
        // The revision reserves a generation fence before delivery. A reservation
        // or a delivered key below that fence cannot establish the selected binding.
        let confirmed_generation = credential
            .current
            .as_ref()
            .filter(|current| {
                rules::delivered_generation(
                    active,
                    credential.delivered,
                    credential.pending.is_some(),
                    current.generation,
                    floor,
                    credential.key_generation,
                )
            })
            .map(|current| current.generation);
        BindingSelection {
            connection: &selection.connection_id,
            in_scope,
            confirmed_generation,
            revision,
            rotation_scheduled,
        }
    });
    match rules::repository_binding(sandbox, managed, credential_valid, selected) {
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
