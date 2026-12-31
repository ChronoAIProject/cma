//! Observe ordinary live credential rotation without lifecycle mutation.

use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::{
    Agent, RuntimeBinding, Sandbox, SandboxCredentialAuthority, ServiceConnectionSelection,
};
use layer2_core::ServiceId;

use crate::agent_access_update_rules::{
    access_delivery_lease, access_scope_update_matches, access_update_evidence, AccessConnection,
    AccessDelivery, AccessRuntime, ApprovedAccessUpdate, ObservedAccessScope, ObservedAccessUpdate,
};

pub struct AccessUpdateRequest<'a> {
    pub hot_runtime: Option<&'a RuntimeBinding>,
    pub operation_fence: Option<u64>,
    pub scope_revision: Option<u64>,
    pub generation_floor: Option<u64>,
    pub owner: &'a str,
    pub services: Result<&'a [ServiceId], AgentAccessError>,
    pub connection: Option<&'a ServiceConnectionSelection>,
    pub agent: &'a str,
    pub conversation: &'a str,
}

pub struct AccessUpdateDelivery<'a, L> {
    pub lease: &'a L,
    pub credential: Option<&'a SandboxCredentialAuthority>,
    pub runtime: Option<&'a RuntimeBinding>,
}

// formal: core — Advance delivery only with the observed credential and original lease. | agent_access_update_rules::access_delivery_lease
pub async fn deliver<'a, L>(
    request: AccessUpdateRequest<'_>,
    agent: &Agent,
    sandbox: &'a Sandbox,
    lease: Option<&'a L>,
    advance: impl AsyncFnOnce(AccessUpdateDelivery<'a, L>) -> Result<(), AgentAccessError>,
) -> Result<(), AgentAccessError> {
    if let Some(delivery) = observe(request, agent, sandbox, lease)? {
        advance(delivery).await?;
    }
    Ok(())
}

// formal: core — Bind the approved scope and lineage before granting delivery on the original lease. | agent_access_update_rules::access_scope_update_matches
fn observe<'a, L>(
    request: AccessUpdateRequest<'_>,
    agent: &Agent,
    sandbox: &'a Sandbox,
    lease: Option<&'a L>,
) -> Result<Option<AccessUpdateDelivery<'a, L>>, AgentAccessError> {
    let (hot_runtime, floor) = access_update_evidence(
        request.hot_runtime,
        request.generation_floor,
        AgentAccessError::Invalid,
    )?;
    let approved: Vec<_> = request
        .services?
        .iter()
        .map(|service| service.as_str())
        .collect();
    let scope = sandbox.credential.service_scope.as_ref();
    let services: Option<Vec<_>> = scope.map(|scope| {
        scope
            .services
            .iter()
            .map(|service| service.as_str())
            .collect()
    });
    let scope = scope
        .zip(services.as_deref())
        .map(|(scope, services)| ObservedAccessScope {
            revision: scope.revision,
            generation_floor: scope.credential_generation_floor,
            owner: scope.authorized_by.as_str(),
            services,
            connection: scope.connection.as_ref().map(connection_view),
        });
    if !access_scope_update_matches(
        ApprovedAccessUpdate {
            runtime: runtime_view(hot_runtime),
            operation_fence: request.operation_fence,
            scope_revision: request.scope_revision,
            generation_floor: floor,
            owner: request.owner,
            services: &approved,
            connection: request.connection.map(connection_view),
        },
        ObservedAccessUpdate {
            runtime: sandbox.runtime.as_ref().map(runtime_view),
            status: sandbox.status,
            operation: sandbox
                .operation_lease()
                .map(|lease| (lease.op_kind, lease.op_fence)),
            scope,
        },
    ) {
        return Err(AgentAccessError::Invalid);
    }

    // The required scope is the effective scope. At Active, settled work means
    // no capture, pending credential or work lease and the runtime checked above.
    let credential = sandbox.credential.current.as_ref();
    let lease = access_delivery_lease(
        request.agent,
        request.conversation,
        floor,
        AccessDelivery {
            status: sandbox.status,
            checkpoint: sandbox.lifecycle.checkpoint_capture.is_some(),
            pending_credential: sandbox.credential.pending.is_some(),
            work_lease: sandbox.work.lease.is_some(),
            delivered: sandbox.credential.delivered,
            revocation_debt: !sandbox.credential.revoke_debt.is_empty(),
            credential_generation: credential.map(|credential| credential.generation),
            agent: agent.id.as_str(),
            conversation: agent.conversation.conversation_id.as_deref(),
            conversation_generation: agent.conversation.runtime_generation,
        },
        lease,
        AgentAccessError::Conflict,
    )?;
    Ok(lease.map(|lease| AccessUpdateDelivery {
        lease,
        credential,
        runtime: sandbox.runtime.as_ref(),
    }))
}

// formal: no decision — Borrow every identity field of the retained runtime.
fn runtime_view(runtime: &RuntimeBinding) -> AccessRuntime<'_> {
    let RuntimeBinding {
        boot_id,
        runtime_id,
        runtime_version,
        provision_generation,
        bound_at,
    } = runtime;
    AccessRuntime {
        boot: boot_id.as_deref(),
        id: runtime_id,
        version: runtime_version,
        generation: *provision_generation,
        bound_at,
    }
}

// formal: no decision — Borrow the unmodified approved service and connection ID.
fn connection_view(connection: &ServiceConnectionSelection) -> AccessConnection<'_> {
    let ServiceConnectionSelection {
        service,
        connection_id,
    } = connection;
    AccessConnection {
        service: service.as_str(),
        id: connection_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::command_test_support::{agent, sandbox, NOW};
    use layer2_core::sandbox::{AgentStatus, SandboxServiceScopeRevision};
    use layer2_core::SubjectId;

    #[tokio::test]
    async fn access_update_checks_delivery_before_advancing_the_original_lease() {
        let runtime = RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "version".into(),
            provision_generation: Some(7),
            bound_at: NOW.into(),
        };
        let services = [ServiceId::new("github")];
        let mut sandbox = sandbox("sandbox", "owner");
        sandbox.runtime = Some(runtime.clone());
        sandbox.credential.current = Some(SandboxCredentialAuthority {
            generation: 4,
            provider_key_id: "provider-key".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: NOW.into(),
            grant_fingerprint: "fingerprint".into(),
        });
        sandbox.credential.delivered = true;
        sandbox.credential.service_scope = Some(SandboxServiceScopeRevision {
            revision: 1,
            services: services.to_vec(),
            connection: None,
            authorized_by: SubjectId::new("owner"),
            authorized_at: NOW.into(),
            credential_generation_floor: 4,
            runtime: runtime.clone(),
            runtime_services: vec![],
        });
        let mut agent = agent(
            "agent",
            "tree",
            "workspace",
            "sandbox",
            "owner",
            AgentStatus::Ready,
        );
        agent.conversation.conversation_id = Some("conversation".into());
        agent.conversation.runtime_generation = Some(7);
        let lease = "worker-lease";
        for (owner, generation, supplied_lease, result, calls) in [
            (
                "foreign",
                5,
                Some(&lease),
                Err(AgentAccessError::Invalid),
                0,
            ),
            ("owner", 4, Some(&lease), Ok(()), 0),
            ("owner", 5, None, Err(AgentAccessError::Conflict), 0),
            (
                "owner",
                5,
                Some(&lease),
                Err(AgentAccessError::Unavailable),
                1,
            ),
        ] {
            sandbox
                .credential
                .service_scope
                .as_mut()
                .unwrap()
                .authorized_by = SubjectId::new(owner);
            sandbox.credential.current.as_mut().unwrap().generation = generation;
            let mut advances = 0;
            let observed = deliver(
                AccessUpdateRequest {
                    hot_runtime: Some(&runtime),
                    operation_fence: Some(0),
                    scope_revision: None,
                    generation_floor: Some(4),
                    owner: "owner",
                    services: Ok(&services),
                    connection: None,
                    agent: "agent",
                    conversation: "conversation",
                },
                &agent,
                &sandbox,
                supplied_lease,
                async |delivery| {
                    advances += 1;
                    assert_eq!(*delivery.lease, lease);
                    assert_eq!(delivery.credential, sandbox.credential.current.as_ref());
                    assert_eq!(delivery.runtime, Some(&runtime));
                    Err(AgentAccessError::Unavailable)
                },
            )
            .await;
            assert_eq!(observed, result);
            assert_eq!(advances, calls);
        }
    }
}
