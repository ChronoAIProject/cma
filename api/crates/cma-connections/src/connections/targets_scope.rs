//! Resolve connection prerequisites for an exact owner selection without consent.
use super::*;
use cma_types::AgentId;

#[path = "targets_github_binding.rs"]
mod github_binding;

pub async fn resolve(
    store: &dyn ConnectionProvenanceLookup,
    baseline_source: &dyn ConnectionBaselineLookup,
    caller: &Caller,
    id: &AgentId,
    services: &[String],
) -> Result<RepositoryTarget, ConnectionError> {
    require_capability(caller, TargetCapability::UseOwnSandboxes)?;
    cma_sandbox_domain::validate_access_services(services, ConnectionError::Changed)?;
    let mut selected = services
        .iter()
        .cloned()
        .map(ServiceId::new)
        .collect::<Vec<_>>();
    selected.sort();
    let selected_ids = selected.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    if !crate::rules::unique_selected_services(&selected_ids) {
        return Err(ConnectionError::Changed);
    }
    let provenance = rules::provenance_read(store.agent_provenance(id).await)?;
    let person = provenance.person_owner.as_ref().map(SubjectId::as_str);
    if !rules::creation_owner_matches(person, caller.subject.as_str()) {
        return Err(ConnectionError::NotFound);
    }
    let agent = &provenance.agent;
    if !rules::scope_agent_matches(
        agent.owner.as_str(),
        caller.subject.as_str(),
        agent.status.is_live(),
        provenance.agent_stopping,
    ) {
        return Err(ConnectionError::NotFound);
    }
    let sandbox = &provenance.sandbox;
    if !rules::scope_sandbox_matches(
        sandbox.owner.as_str(),
        caller.subject.as_str(),
        &sandbox.id.0,
        &agent.sandbox.0,
        sandbox.status == SandboxStatus::Retired,
        sandbox.binding.managed,
    ) {
        return Err(ConnectionError::NotFound);
    }
    let baseline = baseline_source.baseline_services().await?;
    let baseline_ids = baseline.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    if !crate::rules::includes_baseline(&baseline_ids, &selected_ids) {
        return Err(ConnectionError::Changed);
    }
    // Resolving this target establishes only connection prerequisites;
    // it never records consent, issues a key or changes Sandbox scope.
    Ok(RepositoryTarget {
        services: sandbox.profile.services_for_grants(&selected),
        binding: github_binding::binding(
            provenance.agent_runtime_generation,
            sandbox.status,
            &sandbox.binding,
            sandbox.selection.as_ref(),
        ),
    })
}

#[cfg(test)]
#[path = "targets_scope_read_tests.rs"]
mod read_tests;
