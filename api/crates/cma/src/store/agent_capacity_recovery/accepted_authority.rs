//! Authority for one already published recovery operation, never new admission.
//! No principal is synthesized and no expired request authority is retained.
use super::{
    authority::{self, RecoveryAuthority},
    receipts, transactions,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::transaction_scope::TransactionScope, sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_capacity_recovery::{
    accepted_owner::{accepted_recovery_owner_matches, OwnerCreation, RecoveryOwner},
    receipt_read::recovery_receipt_request_matches,
};
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceAccessStore, ResourceOwner, ResourceTarget},
    sandbox::{
        agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest},
        store::SandboxStoreError,
    },
};

pub(super) struct AcceptedAuthority {
    snapshot: ResourceAccessSnapshot,
    request: RecoveryRequest,
}

impl RecoveryAuthority for AcceptedAuthority {
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        &self.snapshot
    }
    fn require(&self) -> Result<(), TransactionLogError> {
        personal(&self.snapshot, &self.request)
    }
    // formal: blocked — Require the exact accepted capability request before revisiting the original owner. | cross-crate call | Core Store proves recovery_receipt_request_matches. This function passes it the stored and the given request and returns Conflict on a mismatch. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::composition::later_progress::capacity_later_service_retries_crash_and_refuses_foreign_or_stale_activation
    fn require_request(&self, request: &RecoveryRequest) -> Result<(), TransactionLogError> {
        if !recovery_receipt_request_matches(
            receipts::request_values(&self.request),
            receipts::request_values(request),
        ) {
            return Err(SandboxStoreError::Conflict.into());
        }
        self.require()
    }
}

// formal: blocked — Require the original creation and personal owner on the validated snapshot. | cross-crate call | Core Store proves accepted_recovery_owner_matches. This function reads the Agent and Sandbox of the snapshot and returns Conflict on a mismatch. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::transactions::capacity_transaction_authority_change_refuses_even_absent_receipt_lookup
fn personal(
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

// formal: no decision — Preserve the declared owner kind and its original subject.
fn recovery_owner(owner: &ResourceOwner) -> RecoveryOwner<'_> {
    match owner {
        ResourceOwner::Person { subject } => RecoveryOwner::Person(subject.as_str()),
        ResourceOwner::Organization { subject } => RecoveryOwner::Organization(subject.as_str()),
    }
}

/// Issue a short-lived in-process capability only after the exact durable result
/// binds the Agent, with positive current-publication proof after later progress.
/// Every call obtains a new capability; capture compares current policy, all
/// parents and shares again.
/// There is intentionally no constructor from a discovery row or owner identity.
pub(super) async fn authorize(
    store: &MongoSandboxStore,
    request: &RecoveryRequest,
) -> Result<AcceptedAuthority, RecoveryError> {
    request.validate()?;
    let snapshot = store
        .resource_access_snapshot(&ResourceTarget::Agent {
            agent_id: request.agent_id.clone(),
        })
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    personal(&snapshot, request).map_err(transactions::error)?;
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(|_| RecoveryError::Unavailable)?;
    let result = async {
        let current =
            authority::capture_snapshot(store, &snapshot, &request.agent_id, &mut scope).await?;
        let agent = current.context()?.agent;
        let stored = receipts::read(store, agent, request, &mut scope)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        receipts::require_current_result(store, agent, &stored, &mut scope).await?;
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
