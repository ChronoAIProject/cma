//! Production effects of the account erasure worker.
//!
//! Each run does one bounded unit of its step for the claimed receipt and
//! returns its progress as a checkpoint. The worker commits that checkpoint in
//! the same transaction as the receipt transition it accompanies, so progress
//! never outlives the lease that produced it. External effects are replayed
//! by their durable identities: the owner/Sandbox Retire key, outbox debt IDs,
//! blob keys and provider key IDs.
use super::{context, optional, Error, Options, Target};
use crate::store::MongoSandboxStore;
use layer2_core::account_deletion::{
    AccountDeletion, AccountErasureEffects, ErasureBlock, ErasureCheckpoint, ErasureFailure,
    ErasureFailureCode, ErasureInventory, ErasureStep, StepOutcome,
};
use layer2_core::document_artifacts::DocumentBlobMaintenance;
use layer2_core::SubjectId;
use layer3_adapter::SandboxAdapter;
use mongodb::Database;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

mod checkpoint;
mod evidence;
mod gateway;
mod homes;
mod inventory;
mod objects;
mod providers;
mod records;
mod residue;
mod sandboxes;

pub(crate) use evidence::{publish_unpublished, publish_until};
pub(crate) use gateway::GatewayResidue;
pub(crate) use providers::{IssuedKey, IssuerKeyAuthority, ManagedKeyAuthority};

/// A step waits this long for asynchronous work it started or observed.
const PENDING: Duration = Duration::from_secs(1);

pub(crate) struct ErasureExecutor {
    db: Database,
    sandboxes: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    keys: Arc<dyn ManagedKeyAuthority>,
    blobs: Option<Arc<dyn DocumentBlobMaintenance>>,
    gateway: Option<Arc<dyn GatewayResidue>>,
    options: Options<'static>,
    deployment_id: String,
}

impl ErasureExecutor {
    pub(crate) fn new(
        db: Database,
        sandboxes: Arc<MongoSandboxStore>,
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        keys: Arc<dyn ManagedKeyAuthority>,
        options: Options<'static>,
        deployment_id: String,
    ) -> Self {
        Self {
            db,
            sandboxes,
            adapter,
            keys,
            blobs: None,
            gateway: None,
            options,
            deployment_id,
        }
    }

    /// The document object store, when this deployment configures one.
    pub(crate) fn with_blobs(mut self, blobs: Option<Arc<dyn DocumentBlobMaintenance>>) -> Self {
        self.blobs = blobs;
        self
    }

    /// The Event Gateway authority, when this deployment configures one.
    pub(crate) fn with_gateway(mut self, gateway: Option<Arc<dyn GatewayResidue>>) -> Self {
        self.gateway = gateway;
        self
    }
}

#[async_trait::async_trait]
impl AccountErasureEffects for ErasureExecutor {
    async fn run(
        &self,
        deletion: &AccountDeletion,
        step: ErasureStep,
    ) -> Result<StepOutcome, ErasureFailure> {
        // A running receipt always names its personal owner.
        let subject = deletion.subject.clone().ok_or(ErasureFailure::Blocked {
            reason: ErasureBlock::OwnerAuthorityUnavailable,
        })?;
        let checkpoint = checkpoint::load(&self.db, deletion).await?;
        match step {
            ErasureStep::Inventory => inventory::run(self, deletion, &subject, checkpoint).await,
            ErasureStep::RetireSandboxes => sandboxes::retire(self, deletion, &subject).await,
            ErasureStep::ReleaseHomes => {
                sandboxes::release(self, deletion, &subject, checkpoint).await
            }
            ErasureStep::EraseRecords => records::run(self, deletion, &subject, checkpoint).await,
            ErasureStep::EraseObjects => objects::erase_objects(self, deletion, &subject).await,
            ErasureStep::RevokeCredentials => {
                providers::revoke_credentials(self, deletion, &subject, &checkpoint).await
            }
            ErasureStep::VerifyNoResidue => {
                residue::run(self, deletion, &subject, &checkpoint).await
            }
        }
    }

    async fn completed(&self, deletion: &AccountDeletion) {
        evidence::publish(&self.db, &deletion.id).await;
        // Any row an earlier failed publication left is retried here too.
        evidence::publish_unpublished(&self.db).await;
    }
}

#[cfg(test)]
impl ErasureExecutor {
    /// The per-Sandbox pre-purge gate, for custody tests in other modules.
    pub(crate) async fn sandbox_released_for_test(
        &self,
        owner: &SubjectId,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<bool, ErasureFailure> {
        homes::sandbox_released(self, owner, sandbox, &providers::Retained::default()).await
    }
}

/// Resume the same step after `PENDING`, keeping the inventory and progress.
fn pending(inventory: ErasureInventory, checkpoint: &checkpoint::Checkpoint) -> StepOutcome {
    StepOutcome::Progressed {
        inventory,
        retry_after: PENDING,
        checkpoint: Some(checkpoint.encode()),
    }
}

/// Finish the step with its durable inventory and progress.
fn done(
    inventory: ErasureInventory,
    counts: BTreeMap<String, u64>,
    checkpoint: &checkpoint::Checkpoint,
) -> StepOutcome {
    StepOutcome::Inventoried {
        inventory,
        counts,
        checkpoint: Some(checkpoint.encode()),
    }
}

fn unavailable() -> ErasureFailure {
    ErasureFailure::Transient {
        reason: ErasureFailureCode::Unavailable,
    }
}

/// The receipt's failure for a record-engine error.
fn record_failure(error: Error) -> ErasureFailure {
    use super::CohortBlock;
    match error {
        Error::CohortBlocked(reason) => ErasureFailure::Blocked {
            reason: ErasureBlock::CohortInterventionRequired {
                reason: match reason {
                    CohortBlock::CorruptRecord { .. } => "corrupt_record",
                    CohortBlock::CollectionAuthority { .. } => "collection_authority",
                    CohortBlock::TransactionDrainQualificationRequired => {
                        "transaction_drain_qualification_required"
                    }
                    CohortBlock::ExecutionErasureQualificationRequired => {
                        "execution_erasure_qualification_required"
                    }
                    CohortBlock::SandboxClaimQualificationRequired => {
                        "sandbox_claim_qualification_required"
                    }
                    CohortBlock::InvalidTransactionDrain { .. } => "invalid_transaction_drain",
                }
                .into(),
            },
        },
        Error::Blocked(block) => ErasureFailure::Blocked {
            reason: block.reason,
        },
        Error::InvalidRecord(collection) => ErasureFailure::Blocked {
            reason: ErasureBlock::CorruptRecord {
                collection: collection.into(),
            },
        },
        Error::Interrupted { error, .. } => record_failure(*error),
        Error::Store(_) => unavailable(),
    }
}

/// Every personal Sandbox row the owner still has, in ID order.
async fn owner_sandboxes(
    executor: &ErasureExecutor,
    subject: &SubjectId,
) -> Result<Vec<layer2_core::sandbox::Sandbox>, ErasureFailure> {
    use layer2_core::sandbox::store::{PageRequest, SandboxStore as _};
    let mut rows = Vec::new();
    let mut cursor = None;
    loop {
        let page = PageRequest::new(layer2_core::sandbox::store::MAX_PAGE_SIZE, cursor)
            .map_err(|_| unavailable())?;
        let page = executor
            .sandboxes
            .list_sandboxes(subject, &page)
            .await
            .map_err(|_| unavailable())?;
        rows.extend(page.items);
        match page.next {
            Some(next) => cursor = Some(next),
            None => return Ok(rows),
        }
    }
}

/// The record-engine target for this receipt.
fn target<'a>(subject: &'a SubjectId, inventory: &'a ErasureInventory) -> Target<'a> {
    Target { subject, inventory }
}

#[cfg(test)]
#[path = "executor_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "executor_contention_tests.rs"]
mod contention_tests;
