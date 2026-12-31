//! Authorized bounded status; a work row alone never proves storage completion.
use super::{
    authority::{self, RecoveryStore},
    observations, receipts,
    records::result_phase,
    result_rules::{recovery_identity_matches, RecoveryIdentity},
    status_projection::{recovery_status_observe, recovery_status_retry_at},
    worker::request_values,
};
use crate::agent_log_segments::{
    capture::CaptureStore,
    incarnation,
    log_store::agent_database,
    transaction_scope::{TransactionIdentity, TransactionScope},
    writer_gate::{self, GateName},
    TransactionLogError,
};
use layer2_core::{
    resource_access::AuthorizedResource,
    sandbox::{
        agent_capacity_recovery::{commands::RecoveryStatus, state::RecoveryRequest},
        store::SandboxStoreError,
    },
    AgentId,
};

/// One status question of an already authorized caller.
pub struct StatusRequest<'a> {
    pub agent: &'a AgentId,
    pub request: Option<&'a RecoveryRequest>,
    pub now: &'a str,
    pub observe_cohort: bool,
}

/// Call in an existing read transaction; no gate, carrier, audit or log writes.
/// The supplied authorization must be freshly obtained by the existing resource
/// service. The transaction rechecks its exact policy and ancestry before release.
// formal: core — Show a phase only for the recorded result of exactly this creation. | MongoDB driver, Layer 2 classification and rollout gate | Capture the access, read the result and ask the authority again before the answer. The optional gate only counts. Also decided by agent_capacity_recovery::status_projection::recovery_status_retry_at, agent_capacity_recovery::status_projection::recovery_status_observe. | agent_capacity_recovery::result_rules::recovery_identity_matches
pub async fn read<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    authorized: &AuthorizedResource,
    input: StatusRequest<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<RecoveryStatus, TransactionLogError> {
    let current = authority::capture(&store.lineage, authorized, input.agent, scope).await?;
    let context = current.context()?;
    let mut status = RecoveryStatus {
        agent_id: input.agent.clone(),
        disposition: context.classify(input.now),
        phase: None,
        attempts: 0,
        retry_at: None,
        operation_key: None,
    };
    if let Some(request) = input.request {
        request
            .validate()
            .map_err(|_| SandboxStoreError::Conflict)?;
        if !recovery_identity_matches(
            RecoveryIdentity {
                agent: input.agent.as_str(),
                key: &context.agent.creation_key,
                fingerprint: &context.agent.creation_fingerprint,
            },
            request_values(request).identity,
        ) {
            return Err(SandboxStoreError::Conflict.into());
        }
        let key = request.key().map_err(|_| SandboxStoreError::Conflict)?;
        if let Some(stored) =
            receipts::read(store.log, store.core, context.agent, request, scope).await?
        {
            let work = stored.work;
            status.phase = Some(work.phase);
            status.attempts = work.attempts;
            status.retry_at = recovery_status_retry_at(result_phase(work.phase), work.ready_at);
            status.operation_key = Some(key);
        }
        // An absent row exposes no phase; it is not a KnownAbort assertion.
    }
    authority::require(authorized)?;
    if recovery_status_observe(input.observe_cohort, input.request) {
        let database = agent_database(store.log);
        match writer_gate::read(&database, GateName::CapacityRecovery, scope.session()).await {
            Ok(Some(gate))
                if gate.policy.selects(
                    context.agent.id.as_str(),
                    context.agent.owner.as_str(),
                    &incarnation(context.agent),
                ) =>
            {
                observations::preflight(status.disposition)
            }
            Ok(_) => {}
            Err(_) => tracing::debug!("Capacity recovery status cohort observation unavailable"),
        }
    }
    Ok(status)
}
