//! Reuse the stored proof and retain its Agent lineage for read-only fallback.
use super::{
    rules::{continues_prefix, PrefixAgent},
    transaction_error, unavailable,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::{
    agent_log_segments::{read_format, read_observation::ReadPort, reads::certified, Head},
    agent_log_storage::legacy_proof::read::{check_creation_in, legacy_proof_for_context},
    agent_stop_evidence::rules::required_value,
    segment_response::LegacyHead,
};
use layer2_core::{
    ids::{AgentId, WorkspaceId, WorktreeId},
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{
    bson::doc,
    options::{FindOneOptions, ReadConcern},
    ClientSession,
};

pub struct ReadHead {
    pub last_seq: u64,
    /// Requires the shared prepared-cohort proof, never metadata presence alone.
    pub prefix_proved: bool,
    pub segmented: Option<Head>,
    workspace_id: WorkspaceId,
    creation_worktree_id: WorktreeId,
}

impl ReadHead {
    // formal: core — Check a row against the lineage of this Agent. | agent_log_reader_rules::creation_lineage
    pub fn validate_lineage(&self, entry: &AgentLogEntry) -> Result<(), SandboxStoreError> {
        validate_lineage(entry, &self.workspace_id, &self.creation_worktree_id)
    }

    // formal: no decision — Copy the last position and lineage of the stored Agent.
    pub fn from_agent(agent: &Agent, prefix_proved: bool) -> Self {
        Self {
            last_seq: agent.conversation.last_seq,
            prefix_proved,
            segmented: None,
            workspace_id: agent.workspace_id.clone(),
            creation_worktree_id: agent.creation_worktree_id().clone(),
        }
    }
}

impl LegacyHead for ReadHead {
    // formal: no decision — Return the last position of the captured head.
    fn last_seq(&self) -> u64 {
        self.last_seq
    }

    // formal: no decision — Return the shared prepared proof of this head.
    fn has_integrity_proof(&self) -> bool {
        self.prefix_proved
    }
}

/// Shared creation-lineage check for legacy and certified segmented readers.
// formal: core — Forward the expected lineage to the shared creation check. | agent_log_reader_rules::creation_lineage
pub fn validate_lineage(
    entry: &AgentLogEntry,
    expected_workspace: &WorkspaceId,
    expected_worktree: &WorktreeId,
) -> Result<(), SandboxStoreError> {
    check_creation_in(entry, expected_workspace, expected_worktree)
}

#[async_trait::async_trait]
pub trait LogReadIntegrity<S>: Send + Sync {
    /// Keep every query in the supplied snapshot. Never prepare, repair,
    /// quarantine or operate a transaction from the public read.
    async fn read_head(
        &self,
        store: &S,
        agent_id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<ReadHead>, SandboxStoreError>;
}

pub struct PreparedIntegrity;

#[async_trait::async_trait]
impl<'s, A: Sync, P: ReadPort> LogReadIntegrity<AgentLogs<'s, A, P>> for PreparedIntegrity {
    // formal: blocked — Read the head without an earlier capture of the Agent. | async trait | No choice here. Decided by agent_log_reads::rules::continues_prefix. | agent_log_window::a_public_window_refuses_before_its_snapshot
    async fn read_head(
        &self,
        store: &AgentLogs<'s, A, P>,
        agent_id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<ReadHead>, SandboxStoreError> {
        read_head(*store, agent_id, session, None, true)
            .await
            .map(|view| view.map(|(head, _)| head))
    }
}

pub struct CapturedIntegrity<'a>(pub &'a Agent);

#[async_trait::async_trait]
impl<'s, A: Sync, P: ReadPort> LogReadIntegrity<AgentLogs<'s, A, P>> for CapturedIntegrity<'_> {
    // formal: blocked — Read the head for the captured Agent. | async trait | No choice here. Decided by agent_log_reads::rules::continues_prefix. | agent_log_window::a_public_window_refuses_before_its_snapshot
    async fn read_head(
        &self,
        store: &AgentLogs<'s, A, P>,
        agent_id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<ReadHead>, SandboxStoreError> {
        read_head(*store, agent_id, session, Some(self.0), true)
            .await
            .map(|view| view.map(|(head, _)| head))
    }
}

// formal: core — Read the head and its Agent and report an absent Agent as not found. | MongoDB driver | The head of a present row names its own rules. | agent_stop_evidence::rules::required_value
pub async fn read_response_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    session: &mut ClientSession,
) -> Result<(ReadHead, Agent), SandboxStoreError> {
    let head = read_head(store, agent_id, session, None, true).await?;
    required_value(head, SandboxStoreError::NotFound)
}

// formal: core — Bind the stored Agent to the captured one before its log head is read. | BSON and MongoDB driver | An absent Agent is not found only for a captured Agent, and the stored format selects the segmented head or the legacy proof. | agent_log_reads::rules::continues_prefix
pub async fn read_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    session: &mut ClientSession,
    expected: Option<&Agent>,
    standalone_snapshot: bool,
) -> Result<Option<(ReadHead, Agent)>, SandboxStoreError> {
    let row = store
        .agents
        .find_one(doc! {"_id":agent_id.as_str()})
        .with_options(
            FindOneOptions::builder()
                .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                .build(),
        )
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let Some(row) = row else {
        return if expected.is_some() {
            Err(SandboxStoreError::NotFound)
        } else {
            Ok(None)
        };
    };
    let agent = P::read_agent(&row)?;
    if let Some(expected) = expected {
        validate_prefix(&agent, expected)?;
    }
    if read_format(&row)?.is_some() {
        let segmented = certified::read_head(store, &row, session, standalone_snapshot)
            .await
            .map_err(transaction_error)?;
        let mut head = ReadHead::from_agent(&agent, false);
        head.segmented = Some(segmented);
        return Ok(Some((head, agent)));
    }
    // Keep the current trusted legacy proof authoritative. Its queries use
    // this same snapshot and cannot initiate preparation or quarantine writes.
    let prefix_proved =
        legacy_proof_for_context(store, &agent, &row, session, standalone_snapshot).await?;
    Ok(Some((ReadHead::from_agent(&agent, prefix_proved), agent)))
}

// formal: core — Accept a later append and refuse a reused ID or a moved lineage. | Layer 2 Agent | Report a sequence conflict. | agent_log_reads::rules::continues_prefix
pub fn validate_prefix(agent: &Agent, expected: &Agent) -> Result<(), SandboxStoreError> {
    if !continues_prefix(prefix_agent(agent), prefix_agent(expected)) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}

// formal: no decision — Borrow the original lineage fields of one Agent.
fn prefix_agent(agent: &Agent) -> PrefixAgent<'_> {
    PrefixAgent {
        id: agent.id.as_str(),
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        creation_worktree: agent.creation_worktree_id().as_str(),
        created_at: &agent.created_at,
        through: agent.conversation.last_seq,
    }
}
