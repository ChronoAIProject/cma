//! Authorized bounded status; a work row alone never proves storage completion.
use cma_core_store::agent_capacity_recovery::{
    result_rules::{recovery_identity_matches, RecoveryIdentity},
    status_projection::{recovery_status_observe, recovery_status_retry_at},
    worker::request_values,
};
use layer2_core::resource_access::AuthorizedResource;
use layer2_core::sandbox::agent_capacity_recovery::{
    commands::RecoveryStatus, state::RecoveryRequest,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::AgentId;

use super::{authority, receipts, records};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{
        incarnation,
        transaction_scope::TransactionScope,
        writer_gate::{self, GateName},
    },
    sandbox_mongo::MongoSandboxStore,
};

/// Call in an existing read transaction; no gate, carrier, audit or log writes.
/// The supplied authorization must be freshly obtained by the existing resource
/// service. The transaction rechecks its exact policy and ancestry before release.
pub(in crate::store) async fn read(
    store: &MongoSandboxStore,
    authorized: &AuthorizedResource,
    id: &AgentId,
    request: Option<&RecoveryRequest>,
    now: &str,
    observe_cohort: bool,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryStatus, TransactionLogError> {
    let current = authority::capture(&authority::records(store), authorized, id, scope).await?;
    let context = current.context()?;
    let mut status = RecoveryStatus {
        agent_id: id.clone(),
        disposition: context.classify(now),
        phase: None,
        attempts: 0,
        retry_at: None,
        operation_key: None,
    };
    if let Some(request) = request {
        request
            .validate()
            .map_err(|_| SandboxStoreError::Conflict)?;
        if !recovery_identity_matches(
            RecoveryIdentity {
                agent: id.as_str(),
                key: &context.agent.creation_key,
                fingerprint: &context.agent.creation_fingerprint,
            },
            request_values(request).identity,
        ) {
            return Err(SandboxStoreError::Conflict.into());
        }
        let key = request.key().map_err(|_| SandboxStoreError::Conflict)?;
        if let Some(stored) =
            receipts::read(store, store.core(), context.agent, request, scope).await?
        {
            let work = stored.work;
            status.phase = Some(work.phase);
            status.attempts = work.attempts;
            status.retry_at =
                recovery_status_retry_at(records::result_phase(work.phase), work.ready_at);
            status.operation_key = Some(key);
        }
        // An absent row exposes no phase; it is not a KnownAbort assertion.
    }
    authority::require(authorized)?;
    if recovery_status_observe(observe_cohort, request) {
        let database = store.client.database(&store.agents.namespace().db);
        match writer_gate::read_scoped(&database, GateName::CapacityRecovery, scope).await {
            Ok(Some(gate))
                if gate.policy.selects(
                    context.agent.id.as_str(),
                    context.agent.owner.as_str(),
                    &incarnation(context.agent),
                ) =>
            {
                super::observations::preflight(status.disposition)
            }
            Ok(_) => {}
            Err(_) => tracing::debug!("Capacity recovery status cohort observation unavailable"),
        }
    }
    Ok(status)
}
