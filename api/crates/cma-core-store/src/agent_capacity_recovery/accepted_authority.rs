//! Authority for one already published recovery operation, never new admission.
//! No principal is synthesized and no expired request authority is retained.
use super::{
    accepted_owner::{accepted_recovery_owner_matches, OwnerCreation},
    authority::{self, RecoveryAuthority, RecoveryStore},
    receipt_read::recovery_receipt_request_matches,
    receipts, transactions,
    worker::request_values,
};
use crate::{
    agent_log_segments::{
        capture::CaptureStore,
        transaction_scope::{TransactionIdentity, TransactionScope},
        TransactionLogError,
    },
    transaction_terminal::guarded::GuardedTerminal as _,
};
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceAccessStore, ResourceTarget},
    sandbox::{
        agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest},
        store::SandboxStoreError,
    },
};

#[doc(hidden)]
pub mod rules;
use rules::{recorded_result, recovery_owner};

pub struct AcceptedAuthority {
    snapshot: ResourceAccessSnapshot,
    request: RecoveryRequest,
}

impl RecoveryAuthority for AcceptedAuthority {
    // formal: no decision — Borrow the snapshot of the accepted work.
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        &self.snapshot
    }
    // formal: no decision — Ask for the original personal owner again.
    fn require(&self) -> Result<(), TransactionLogError> {
        personal(&self.snapshot, &self.request)
    }
    // formal: no decision — Compare the request first and then ask for the owner.
    fn require_request(&self, request: &RecoveryRequest) -> Result<(), TransactionLogError> {
        bound_request(&self.request, request)?;
        self.require()
    }
}

#[doc(hidden)]
// formal: core — Require the exact accepted capability request before revisiting the original owner. | Layer 2 request | Compare the borrowed request values and refuse with the conflict. | agent_capacity_recovery::receipt_read::recovery_receipt_request_matches
pub fn bound_request(
    accepted: &RecoveryRequest,
    request: &RecoveryRequest,
) -> Result<(), TransactionLogError> {
    if !recovery_receipt_request_matches(request_values(accepted), request_values(request)) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

#[doc(hidden)]
// formal: core — Require the original creation and personal owner on the validated snapshot. | Layer 2 access scope | Let the domain validate the scope of the Agent and compare the borrowed texts. Also decided by agent_capacity_recovery::accepted_authority::rules::recovery_owner. | agent_capacity_recovery::accepted_owner::accepted_recovery_owner_matches
pub fn personal(
    snapshot: &ResourceAccessSnapshot,
    request: &RecoveryRequest,
) -> Result<(), TransactionLogError> {
    let agent = snapshot
        .lineage
        .agent
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let target = ResourceTarget::Agent {
        agent_id: request.agent_id.clone(),
    };
    let scope = snapshot
        .scope(&target)
        .map_err(|_| SandboxStoreError::Conflict)?;
    if !accepted_recovery_owner_matches(
        recovery_owner(&scope.owner),
        agent.owner.as_str(),
        OwnerCreation {
            key: &agent.creation_key,
            fingerprint: &agent.creation_fingerprint,
        },
        OwnerCreation {
            key: &request.creation_key,
            fingerprint: &request.creation_fingerprint,
        },
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

/// Issue a short-lived in-process capability only after the exact durable result
/// binds the Agent, with positive current-publication proof after later progress.
/// Every call obtains a new capability; capture compares current policy, all
/// parents and shares again.
/// There is intentionally no constructor from a discovery row or owner identity.
// formal: core — Issue the authority only for a recorded result of the original personal owner. | MongoDB driver and Layer 2 access store | Read the access first, compare it again in one read transaction, then read the recorded result and require that it is current. Always abort that transaction. | agent_capacity_recovery::accepted_authority::rules::recorded_result
pub async fn authorize<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    access: &dyn ResourceAccessStore,
    request: &RecoveryRequest,
) -> Result<AcceptedAuthority, RecoveryError> {
    request.validate()?;
    let snapshot = access
        .resource_access_snapshot(&ResourceTarget::Agent {
            agent_id: request.agent_id.clone(),
        })
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    personal(&snapshot, request).map_err(transactions::error)?;
    let mut session = store
        .log
        .client()
        .start_session()
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let result = async {
        let current =
            authority::capture_snapshot(&store.lineage, &snapshot, &request.agent_id, &mut scope)
                .await?;
        let agent = current.context()?.agent;
        let stored = receipts::read(store.log, store.core, agent, request, &mut scope).await?;
        let stored = recorded_result(stored).map_err(|_| SandboxStoreError::Conflict)?;
        receipts::require_current_result(store.log, agent, &stored, &mut scope).await?;
        Ok::<_, TransactionLogError>(())
    }
    .await;
    let _ = scope.release().abort_guarded().await;
    result.map_err(transactions::error)?;
    Ok(AcceptedAuthority {
        snapshot,
        request: request.clone(),
    })
}
