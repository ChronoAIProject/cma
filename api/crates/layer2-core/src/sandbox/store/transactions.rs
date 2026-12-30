use std::sync::Arc;

use async_trait::async_trait;

use super::{SandboxLifecycleCommand, SandboxLifecycleCommandResult, SandboxStoreError};
use crate::sandbox::{Agent, Sandbox, SandboxEventKind, Workspace, Worktree};
use crate::{SandboxId, SubjectId};

/// Encodes a confirmed retired or retiring Sandbox aggregate into the caller's
/// opaque durable operation replay bytes.
pub type RetireOutcomeEncoder =
    dyn Fn(&Sandbox) -> Result<Vec<u8>, SandboxStoreError> + Send + Sync;

/// Result of attempting a direct owner retirement with a folded durable
/// operation claim in the same store transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectRetireWithClaim {
    /// Store does not fold operation claims or the observed sandbox/claim state
    /// requires the standard outer reservation path.
    Fallback,
    /// Retirement committed (or replayed) with the exact recorded outcome bytes.
    Completed(Vec<u8>),
    /// An active claim for this key carries a different request fingerprint.
    FingerprintMismatch,
}

#[derive(Debug, Clone)]
pub struct RepositoryPreparationRuntime {
    pub binding: crate::sandbox::RuntimeBinding,
    pub generation: u64,
    pub key_generation: u64,
}

#[derive(Debug, Clone)]
pub enum SandboxTransaction {
    CreateWorktreeAndAgent {
        worktree: Box<Worktree>,
        agent: Box<Agent>,
        event_at: String,
        event: SandboxEventKind,
    },
    SaveSandboxAndAppend {
        /// Internal authority for deferred command revival; absent on legacy
        /// owner/system lifecycle transactions. Never serialized into aggregates.
        command_revival: Option<Arc<crate::sandbox::agent_io::CommandRevivalAuthorization>>,
        released_runtime: Option<layer3_adapter::ReleasedRuntime>,
        expected_revision: u64,
        sandbox: Box<Sandbox>,
        event_at: String,
        event: SandboxEventKind,
    },
    SaveWorkspaceAndAppend {
        /// Runtime that returned a terminal initial repository preparation failure.
        repository_runtime: Option<Box<RepositoryPreparationRuntime>>,
        expected_revision: u64,
        workspace: Box<Workspace>,
        event_at: String,
        event: SandboxEventKind,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxTransactionOutcome {
    Applied,
    /// The last Agent stopped under this claim and the save made retirement due.
    RetirementMadeDue,
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxTransactionError {
    #[error("sandbox transaction did not commit: {0}")]
    Aborted(String),
    #[error("sandbox transaction commit is unresolved: {0}")]
    Unresolved(String),
    #[error(transparent)]
    Store(#[from] SandboxStoreError),
}

impl From<SandboxTransactionError> for SandboxStoreError {
    fn from(error: SandboxTransactionError) -> Self {
        match error {
            SandboxTransactionError::Store(error) => error,
            error => Self::Unavailable(error.to_string()),
        }
    }
}

#[async_trait]
pub trait SandboxTransactionStore: Send + Sync {
    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError>;

    /// Commit authorized message revival and return the confirmed aggregate.
    /// A store that adds admission fields while writing returns that same row.
    async fn commit_command_revival(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<Sandbox, SandboxStoreError> {
        let SandboxTransaction::SaveSandboxAndAppend {
            command_revival: Some(_),
            sandbox,
            ..
        } = &transaction
        else {
            return Err(SandboxStoreError::InvalidTransaction(
                "expected an authorized command revival",
            ));
        };
        let sandbox = (**sandbox).clone();
        self.commit(transaction).await?;
        Ok(sandbox)
    }

    /// Propose the shard owner and store clock for a fresh message-triggered
    /// Revive. Stores without routing leave the lease for their dispatcher.
    async fn command_revival_admission(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<(String, std::time::SystemTime)>, SandboxStoreError> {
        Ok(None)
    }

    /// Admit operator retirement at the supplied Sandbox revision and incumbent
    /// fence. The store allocates the lease and commits the transition and event.
    async fn admit_operator_retirement(
        &self,
        _sandbox: &Sandbox,
        _requested_at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "operator retirement admission is unavailable".into(),
        ))
    }

    /// Apply Pause or Revive against the exact observed parent and lease. The
    /// store issues any successor lease and atomically commits the parent and
    /// event. Return Scheduled only when the write is confirmed. Both command
    /// writers report unresolved commits as Unavailable.
    async fn commit_sandbox_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError>;

    /// Select the ProvisionSandbox successor under the store's current custody.
    /// The launch repair transaction must recheck custody and the predecessor.
    async fn launch_grant_repair_lease(
        &self,
        _sandbox: &Sandbox,
        _launch_id: &str,
        _requested_at: &str,
    ) -> Result<crate::sandbox::lifecycle::ActiveOpLease, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "launch grant repair custody is unavailable".into(),
        ))
    }

    /// Seal retirement of the authorized owner's Sandbox and return the
    /// confirmed aggregate. Implementations compare the supplied preimage.
    async fn retire_owned_sandbox(
        &self,
        _sandbox: &Sandbox,
        _requested_at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "owner retirement is unavailable".into(),
        ))
    }

    /// Seal retirement directly by owner and Sandbox ID without a caller pre-read.
    /// Stores without transactional pre-validation return `Ok(None)` so the
    /// service falls back to `retire_owned_sandbox`.
    async fn try_retire_owned_sandbox_direct(
        &self,
        _owner: &SubjectId,
        _id: &SandboxId,
        _requested_at: &str,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        Ok(None)
    }

    /// Seal retirement directly with an atomic durable operation-claim lookup
    /// and completed-outcome write in the same transaction. Stores without
    /// folded claim support return `Ok(DirectRetireWithClaim::Fallback)`.
    async fn try_retire_owned_sandbox_with_claim(
        &self,
        _owner: &SubjectId,
        _id: &SandboxId,
        _requested_at: &str,
        _claim: &crate::OperationClaim,
        _encode_outcome: Arc<RetireOutcomeEncoder>,
    ) -> Result<DirectRetireWithClaim, SandboxStoreError> {
        Ok(DirectRetireWithClaim::Fallback)
    }

    async fn commit_with_outcome(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
        self.commit(transaction).await?;
        Ok(SandboxTransactionOutcome::Applied)
    }
}

pub fn operator_retirement_operation_id(sandbox: &Sandbox) -> String {
    crate::DeterministicKeyTree::ingress_scope_key(
        sandbox.owner.as_str(),
        "operator-retire-sandbox",
        &format!("{}:{}", sandbox.revision, sandbox.id.as_str()),
    )
}
