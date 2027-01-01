//! Supply authorized Agent and home observations to the Documents service.

use async_trait::async_trait;
use cma_documents::answer_deliverables::{
    DeliverableAnswerReads, DeliverableFiles, DeliverablePorts, DeliverableRuntimeAuth,
    DeliverableRuntimeLineage, DeliverableRuntimeRefusal, DeliverableRuntimeRequester,
    DeliverableTask, DeliverableTaskAgent, DeliverableTaskSave, DeliverableTaskStore,
};
use cma_documents::deliverable_runtime_authority::{
    runtime_requester_matches, DeliverableRuntimeBinding, DeliverableRuntimeIdentity,
    RuntimeRequesterView,
};
use cma_documents::deliverable_status::ObservedDeliverableFailure;
use layer3_adapter::AgentFileReadReceipt;

use super::{
    agent_access::AgentAccessError,
    agent_access_tool::{AgentAccessRequester, AgentAccessToolAuthenticator},
    agent_filesystem::{AgentFileError, AgentFileService},
    agent_reads::AgentFinalAnswer,
    store::{AgentStore, SandboxStoreError},
    task_acceptance::{TaskAcceptance, TaskAcceptanceSummary},
    Agent, AgentLineage, AgentReadError, AgentReadService, RuntimeBinding,
};
use crate::{
    ids::AgentCommandId,
    resource_access::{AccessError, CallerContext, ResourceAccessError, ResourceAccessService},
    AgentId, Caller,
};

#[cfg(test)]
#[path = "deliverable_ports_tests.rs"]
mod tests;

pub use cma_documents::answer_deliverables::{
    AnswerDeliverable, AnswerDeliverableReading, AnswerDeliverables, DeliverableDescription,
    DeliverableReference, DeliverableResource, DeliverableStatus,
};

pub type DeliverableAccess<'a> =
    cma_documents::answer_deliverables::DeliverableAccess<'a, CallerContext>;
pub type DeliverableError = cma_documents::answer_deliverables::DeliverableError<
    AgentReadError,
    ResourceAccessError,
    AgentFileError,
>;
pub type AnswerDeliverableService =
    cma_documents::answer_deliverables::AnswerDeliverableService<AgentDeliverablePorts>;

pub struct AgentDeliverablePorts;

impl DeliverablePorts for AgentDeliverablePorts {
    type Artifacts = ResourceAccessService;
    type Reads = AgentReadService;
    type Files = AgentFileService;
    type Tasks = dyn AgentStore;

    fn sandbox_home() -> &'static str {
        super::workspace::SANDBOX_HOME
    }

    // formal: blocked — Layer 2 AgentFileError carries opaque adapter and access errors. The raw bridge supplies the actual variant to deliverable_service_status, runtime_file_fallback and retained_file_read_changed. | sandbox::answer_deliverables::tests::file_status_uses_the_original_nested_error_variant
    fn file_failure(error: &AgentFileError) -> ObservedDeliverableFailure {
        use ObservedDeliverableFailure::*;
        match error {
            AgentFileError::NotFound => FileMissing,
            AgentFileError::TooLarge => FileTooLarge,
            AgentFileError::NotReady => FileNotReady,
            AgentFileError::Access(error) => {
                if Self::artifact_refused(error) {
                    FileAccessRefused
                } else {
                    Other
                }
            }
            AgentFileError::RuntimeCapacity(_)
            | AgentFileError::CreditRestricted
            | AgentFileError::Invalid
            | AgentFileError::NameTooLong
            | AgentFileError::Conflict
            | AgentFileError::RenameDisabled
            | AgentFileError::NameTaken
            | AgentFileError::RenamePermission
            | AgentFileError::Unsupported
            | AgentFileError::Unavailable => Other,
        }
    }

    fn invalid_file_path() -> AgentFileError {
        AgentFileError::Invalid
    }

    // formal: blocked — Layer 2 ResourceAccessError carries opaque store and membership errors. The raw bridge supplies the original access refusal to deliverable_service_status. | sandbox::answer_deliverables::tests::file_status_uses_the_original_nested_error_variant
    fn artifact_refused(error: &ResourceAccessError) -> bool {
        matches!(
            error,
            ResourceAccessError::Access(AccessError::NotFound | AccessError::Forbidden),
        )
    }
}

#[async_trait]
impl DeliverableAnswerReads<CallerContext> for AgentReadService {
    type Error = AgentReadError;
    type Answer = AgentFinalAnswer;
    type TaskAgent = Agent;
    type Lineage = AgentLineage;

    async fn check_agent(&self, caller: &Caller, agent: &AgentId) -> Result<(), AgentReadError> {
        self.read(caller, agent).await.map(|_| ())
    }

    async fn final_answer(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent: &AgentId,
        answer: u64,
    ) -> Result<AgentFinalAnswer, AgentReadError> {
        self.final_answer(caller, context, credential, agent, answer)
            .await
    }

    async fn validate_final_answer(&self, answer: &AgentFinalAnswer) -> Result<(), AgentReadError> {
        self.validate_final_answer(answer).await
    }

    fn answer_turn(&self, answer: &AgentFinalAnswer) -> u64 {
        answer.turn_sequence
    }

    fn answer_content<'a>(&self, answer: &'a AgentFinalAnswer) -> &'a str {
        &answer.message.content
    }

    async fn require_owned_final_answer(
        &self,
        caller: &Caller,
        agent: &AgentId,
        answer: u64,
    ) -> Result<(), AgentReadError> {
        self.require_owned_final_answer(caller, agent, answer).await
    }

    async fn lineage(
        &self,
        caller: &Caller,
        agent: &AgentId,
    ) -> Result<AgentLineage, AgentReadError> {
        self.lineage(caller, agent).await
    }

    fn runtime_lineage<'a>(&self, lineage: &'a AgentLineage) -> DeliverableRuntimeLineage<'a> {
        DeliverableRuntimeLineage {
            worktree_path: &lineage.worktree.path,
            identity: DeliverableRuntimeIdentity {
                sandbox_id: lineage.sandbox.id.as_str(),
                sandbox_created_at: &lineage.sandbox.created_at,
                workspace_id: lineage.agent.workspace_id.as_str(),
                worktree_id: lineage.agent.worktree_id.as_str(),
                agent_created_at: &lineage.agent.created_at,
                creation_fingerprint: &lineage.agent.creation_fingerprint,
                conversation: lineage.agent.conversation.conversation_id.as_deref(),
                runtime: lineage.sandbox.runtime.as_ref().map(runtime_binding),
            },
        }
    }

    async fn task_agent(&self, caller: &Caller, agent: &AgentId) -> Result<Agent, AgentReadError> {
        self.read(caller, agent).await
    }
}

#[async_trait]
impl DeliverableFiles<CallerContext> for AgentFileService {
    type Error = AgentFileError;
    type Receipt = AgentFileReadReceipt;

    async fn check_read(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent: &AgentId,
        path: &str,
    ) -> Result<(), AgentFileError> {
        self.check_read(caller, context, credential, agent, path)
            .await
    }

    async fn read(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<AgentFileReadReceipt, AgentFileError> {
        self.read(caller, context, credential, agent, path, max_bytes)
            .await
    }

    fn receipt<'a>(&self, receipt: &'a AgentFileReadReceipt) -> (&'a str, u64, &'a str) {
        (&receipt.path, receipt.size_bytes, &receipt.sha256)
    }

    fn content(&self, receipt: &AgentFileReadReceipt) -> Result<Vec<u8>, AgentFileError> {
        receipt
            .content()
            .map_err(layer3_adapter::AdapterError::from)
            .map_err(AgentFileError::from)
    }
}

fn runtime_binding(runtime: &RuntimeBinding) -> DeliverableRuntimeBinding<'_> {
    DeliverableRuntimeBinding {
        boot_id: runtime.boot_id.as_deref(),
        runtime_id: &runtime.runtime_id,
        runtime_version: &runtime.runtime_version,
        provision_generation: runtime.provision_generation,
        bound_at: &runtime.bound_at,
    }
}

// formal: no decision — Borrow the requester's original IDs and runtime fields.
fn readback_requester(identity: &AgentAccessRequester) -> RuntimeRequesterView<'_> {
    RuntimeRequesterView {
        agent: identity.agent_id.as_str(),
        owner: identity.owner.as_str(),
        sandbox: identity.sandbox_id.as_str(),
        conversation: &identity.conversation,
        runtime: runtime_binding(&identity.runtime),
    }
}

// formal: blocked — Layer 2 AgentAccessError is the result of the async authenticator. The raw bridge converts its original variant for deliverable_runtime_refusal. | sandbox::answer_deliverables::tests::runtime_authentication_discloses_only_unavailability
fn runtime_refusal(error: AgentAccessError) -> DeliverableRuntimeRefusal {
    match error {
        AgentAccessError::Unavailable => DeliverableRuntimeRefusal::Unavailable,
        _ => DeliverableRuntimeRefusal::NotFound,
    }
}

#[async_trait]
impl DeliverableRuntimeAuth for dyn AgentAccessToolAuthenticator + '_ {
    type Identity = AgentAccessRequester;

    async fn authenticate(
        &self,
        credential: &str,
    ) -> Result<AgentAccessRequester, DeliverableRuntimeRefusal> {
        AgentAccessToolAuthenticator::authenticate(self, credential)
            .await
            .map_err(runtime_refusal)
    }

    // formal: blocked — The dyn AgentAccessToolAuthenticator adapter forwards the same requester pair to the cma-documents runtime_requester_matches rule through matches_runtime_readback. | sandbox::answer_deliverables::tests::runtime_readback_keeps_creation_provenance_as_well_as_requester_keys
    fn matches_readback(&self, first: &AgentAccessRequester, second: &AgentAccessRequester) -> bool {
        matches_runtime_readback(first, second)
    }

    fn requester<'a>(&self, identity: &'a AgentAccessRequester) -> DeliverableRuntimeRequester<'a> {
        DeliverableRuntimeRequester {
            owner: &identity.owner,
            agent_id: &identity.agent_id,
            identity: DeliverableRuntimeIdentity {
                sandbox_id: identity.sandbox_id.as_str(),
                sandbox_created_at: &identity.creation.sandbox_created_at,
                workspace_id: identity.creation.workspace_id.as_str(),
                worktree_id: identity.creation.worktree_id.as_str(),
                agent_created_at: &identity.creation.agent_created_at,
                creation_fingerprint: &identity.creation.creation_fingerprint,
                conversation: Some(&identity.conversation),
                runtime: Some(runtime_binding(&identity.runtime)),
            },
        }
    }
}

// formal: blocked — Rust's derived AgentCreationProvenance Eq supplies complete creation equality after the cma-documents runtime_requester_matches rule checks the original requester fields. | sandbox::answer_deliverables::tests::runtime_readback_keeps_creation_provenance_as_well_as_requester_keys
fn matches_runtime_readback(first: &AgentAccessRequester, second: &AgentAccessRequester) -> bool {
    runtime_requester_matches(readback_requester(first), readback_requester(second), || {
        first.creation == second.creation
    })
}

impl DeliverableTask for TaskAcceptance {
    type Summary = TaskAcceptanceSummary;

    fn id(&self) -> &AgentCommandId {
        &self.task_id
    }

    fn turn_sequence(&self) -> u64 {
        self.turn_sequence
    }

    fn confirmed(&self, reading: &AnswerDeliverableReading) -> bool {
        self.confirmed(reading)
    }

    fn accept_delivery(&mut self, reading: &AnswerDeliverableReading, verified_at: &str) -> bool {
        self.accept_delivery(reading, verified_at)
    }

    fn summary(&self) -> TaskAcceptanceSummary {
        self.summary()
    }
}

impl DeliverableTaskAgent for Agent {
    type Task = TaskAcceptance;

    fn task(&mut self) -> Option<&mut TaskAcceptance> {
        self.conversation.observations.task_acceptance.as_mut()
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }
}

#[async_trait]
impl DeliverableTaskStore for dyn AgentStore + '_ {
    type Agent = Agent;

    async fn save_agent(&self, expected_revision: u64, agent: Agent) -> DeliverableTaskSave {
        task_save_observation(AgentStore::save_agent(self, expected_revision, agent).await)
    }
}

// formal: blocked — The async Layer 2 store returns SandboxStoreError with opaque aggregate and budget payloads. The raw bridge preserves Conflict, NotFound and the write receipt for deliverable_task_save_action. | sandbox::answer_deliverables::tests::only_a_real_store_revision_conflict_retries_task_delivery
fn task_save_observation(observed: Result<(), SandboxStoreError>) -> DeliverableTaskSave {
    use SandboxStoreError::*;

    match observed {
        Ok(()) => DeliverableTaskSave::Saved,
        Err(Conflict) => DeliverableTaskSave::Conflict,
        Err(NotFound) => DeliverableTaskSave::NotFound,
        Err(
            AccountDeletionInProgress
            | Budget(_)
            | CreditRestricted
            | AdmissionPaused
            | SessionCapacityUnavailable
            | TransactionCleanupCapacityExhausted
            | Duplicate
            | AuthorityEnded
            | CheckpointInProgress
            | LifecycleBusy { .. }
            | SequenceConflict
            | CaptureAdvanced
            | CommandOutputMismatch
            | AgentLogCapacityExceeded
            | LimitReached { .. }
            | GlobalCapacityReached
            | SandboxNotReady
            | RetainedRuntimeUnverified
            | WorkspaceRemovalSandboxPaused
            | WorkspaceNameConflict
            | WorkspaceLimitReached { .. }
            | WorkspaceHasLiveAgents
            | WorkspaceOriginConflict
            | WorkspaceRecoveryConflict
            | SandboxOriginConflict
            | WorkspaceNotReady
            | AgentLimitReached { .. }
            | FirstMessageAttributionInvalid
            | AgentCreationConflict
            | InvalidPage
            | InvalidTransaction(_)
            | Unavailable(_)
            | AgentMessageUpdateUnpublished(_)
            | Corrupt(_),
        ) => DeliverableTaskSave::Unavailable,
    }
}
