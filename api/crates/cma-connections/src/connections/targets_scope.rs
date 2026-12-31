//! Resolve connection prerequisites for an exact owner selection without consent.
use super::*;
use crate::connections::prerequisite::credential_kind;
use layer2_core::AgentId;

#[path = "targets_github_binding.rs"]
mod github_binding;

// formal: core — Validate the unique requested services, exact creation owner, live Agent/Sandbox lineage and baseline grant list before projection. | rules::connection_sandbox_scope
pub async fn resolve(
    store: &dyn AgentProvenanceStore,
    policy: &dyn SandboxPolicySource,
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
    let snapshot = store
        .agent_provenance_snapshot(id)
        .await
        .map_err(|error| match error {
            layer2_core::sandbox::store::SandboxStoreError::NotFound => ConnectionError::NotFound,
            _ => ConnectionError::Unavailable,
        })?;
    let creation = snapshot
        .creation_provenance(id)
        .map_err(|_| ConnectionError::NotFound)?;
    let person = match &creation.owner {
        layer2_core::resource_access::ResourceOwner::Person { subject } => Some(subject.as_str()),
        _ => None,
    };
    if !crate::rules::creation_owner_matches(person, caller.subject.as_str()) {
        return Err(ConnectionError::NotFound);
    }
    let agent = snapshot
        .resource
        .lineage
        .agent
        .as_ref()
        .filter(|agent| {
            crate::rules::scope_agent_matches(
                agent.owner.as_str(),
                caller.subject.as_str(),
                agent.status.is_live(),
                agent.requested_stop_reason.is_some(),
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    let sandbox = Some(&snapshot.resource.lineage.sandbox)
        .filter(|sandbox| {
            crate::rules::connection_sandbox_scope(
                sandbox.owner.as_str(),
                caller.subject.as_str(),
                &sandbox.id.0,
                &agent.sandbox_id.0,
                sandbox.status as u8,
                credential_kind(&sandbox.credential.source),
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    let baseline = crate::rules::connection_policy_read(policy.current_sandbox_policy().await)
        .ok_or(ConnectionError::Unavailable)?
        .baseline_services;
    let baseline_ids = baseline.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    if !crate::rules::includes_baseline(&baseline_ids, &selected_ids) {
        return Err(ConnectionError::Changed);
    }
    // Resolving this target establishes only connection prerequisites;
    // it never records consent, issues a key or changes Sandbox scope.
    Ok(RepositoryTarget {
        services: sandbox
            .profile
            .content
            .connection_services_for_grants(&selected),
        binding: github_binding::binding(agent, sandbox),
    })
}
