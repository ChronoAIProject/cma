//! Resolve connection prerequisites for an exact owner selection without consent.
use super::*;
use layer2_core::AgentId;

#[path = "targets_github_binding.rs"]
mod github_binding;

// formal: core — Validate the unique requested services, exact creation owner, live Agent/Sandbox lineage and baseline grant list before projection. | rules::connection_sandbox_scope
pub async fn resolve(
    store: &dyn ConnectionProvenanceLookup,
    baseline: &dyn ConnectionBaselineLookup,
    caller: &Caller,
    id: &AgentId,
    services: &[String],
) -> Result<RepositoryTarget, ConnectionError> {
    require_capability(caller, TargetCapability::UseOwnSandboxes)?;
    layer2_core::sandbox::agent_access::validate_access_services(services)
        .map_err(|_| ConnectionError::Changed)?;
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
    let snapshot = rules::provenance_read(store.agent_provenance(id).await)?;
    if !rules::creation_owner_matches(
        snapshot.person_owner.as_ref().map(SubjectId::as_str),
        caller.subject.as_str(),
    ) || !rules::scope_agent_matches(
        snapshot.agent.owner.as_str(),
        caller.subject.as_str(),
        snapshot.agent.status.is_live(),
        snapshot.agent_stopping,
    ) {
        return Err(ConnectionError::NotFound);
    }
    let sandbox = Some(&snapshot.sandbox)
        .filter(|sandbox| {
            crate::rules::connection_sandbox_scope(
                sandbox.owner.as_str(),
                caller.subject.as_str(),
                &sandbox.id.0,
                &snapshot.agent.sandbox.0,
                sandbox.status as u8,
                sandbox.source,
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    let baseline = target_baseline::read(baseline).await?;
    let baseline_ids = baseline.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    if !crate::rules::includes_baseline(&baseline_ids, &selected_ids) {
        return Err(ConnectionError::Changed);
    }
    // Resolving this target establishes only connection prerequisites;
    // it never records consent, issues a key or changes Sandbox scope.
    let services = sandbox.content.services_for_grants(&selected);
    let (observed, selection) = sandbox.content.binding_observations();
    Ok(RepositoryTarget {
        services,
        binding: github_binding::binding(
            snapshot.agent_runtime_generation,
            sandbox.status,
            sandbox.source,
            &observed,
            selection.as_ref(),
        ),
    })
}

#[cfg(test)]
#[path = "targets_scope_read_tests.rs"]
mod read_tests;
