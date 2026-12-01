use std::sync::Arc;

use async_trait::async_trait;

use super::{SandboxLifecycleCommand, SandboxLifecycleCommandResult, SandboxStoreError};
use crate::sandbox::binding::BindingAdmissionFence;
use crate::sandbox::{Agent, Sandbox, SandboxEventKind, Workspace, Worktree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSandboxRetirementRole {
    Current,
    Previous,
}

#[derive(Debug, Clone)]
pub struct BindingSandboxRetirement {
    pub binding: BindingAdmissionFence,
    pub role: BindingSandboxRetirementRole,
    pub sandbox: Sandbox,
    pub operation_id: String,
    pub requested_at: String,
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

    /// Recheck the binding role and Sandbox preimage in the transaction that
    /// seals retirement. An exact replay returns the confirmed Sandbox.
    async fn retire_binding_sandbox(
        &self,
        _request: &BindingSandboxRetirement,
    ) -> Result<Sandbox, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "binding retirement is unavailable".into(),
        ))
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
