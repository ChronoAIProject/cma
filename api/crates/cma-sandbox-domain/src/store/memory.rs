//! Sandbox data held inside the caller's shared in-memory transaction.

use std::collections::{BTreeMap, HashMap};

use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

use crate::agent::Agent;
use crate::agent_log_records::AgentLogEntry;
use crate::lease::ActiveOpLease;
use crate::provenance_records::AgentCreationProvenance;
use crate::quota::SandboxQuotaOverride;
use crate::sandbox::Sandbox;
use crate::sandbox_event::SandboxEvent;
use crate::workspace::Workspace;
use crate::worktree::Worktree;

mod agent_rules;
mod agents;
mod events;
mod hierarchy;
mod macros;
mod names;
mod retry_step;
mod sandbox_events;
mod sandbox_rules;
mod sandboxes;
mod sessions;

pub use agent_rules::{
    agent_belongs_to_owner, agent_occupies_worktree, check_fresh_agent, sandbox_agent_row,
};
pub use events::{
    bounded_events, check_retained_entry, event_is_after, history_fault_error, next_event_sequence,
    sandbox_event_sequence,
    HistoryFault, RetainedStream,
};
pub use macros::{check_guarded_save, check_record_creation, check_record_save, check_reserved_creation};
pub use names::{store_page_key, store_parent_matches, workspace_name_occupied, worktree_name_occupied};
pub use retry_step::{lifecycle_retry_selection, lifecycle_retry_step, LifecycleRetryStep};
pub use sandbox_rules::{check_direct_sandbox_admission, maintenance_candidate, sandbox_name_reserved};
pub use sessions::{
    check_session_dimensions, check_session_lease, check_session_observation, check_session_open,
    check_session_stored, session_blocks_maintenance, session_survives_observation,
};

#[derive(Clone)]
pub struct MemoryAgentDeleteWitness {
    pub lease: ActiveOpLease,
    pub agent_revision: u64,
    pub worktree_id: WorktreeId,
    pub worktree_revision: u64,
    pub terminal_seq: u64,
}

/// The caller clones and commits this state with the other transaction records.
#[derive(Clone)]
pub struct MemoryState<Request = ()> {
    pub runtime_loss_images: HashMap<SandboxId, (String, String)>,
    pub sandbox_events: HashMap<SandboxId, Vec<SandboxEvent>>,
    pub sandbox_quotas: HashMap<SubjectId, SandboxQuotaOverride>,
    pub agent_creation_provenance: HashMap<AgentId, AgentCreationProvenance>,
    pub agent_delete_witnesses: HashMap<AgentId, MemoryAgentDeleteWitness>,
    pub agent_logs: HashMap<AgentId, Vec<AgentLogEntry>>,
    pub agents: HashMap<AgentId, Agent>,
    pub agent_reuse_bindings: HashMap<(SubjectId, String), (AgentId, String)>,
    pub sandboxes: HashMap<SandboxId, Sandbox<Request>>,
    pub sandbox_sessions: BTreeMap<(SandboxId, String), String>,
    pub workspaces: HashMap<WorkspaceId, Workspace>,
    pub worktrees: HashMap<WorktreeId, Worktree>,
}

impl<Request> Default for MemoryState<Request> {
    // formal: no decision — Initialize every transaction collection as empty.
    fn default() -> Self {
        Self {
            runtime_loss_images: HashMap::new(),
            sandbox_events: HashMap::new(),
            sandbox_quotas: HashMap::new(),
            agent_creation_provenance: HashMap::new(),
            agent_delete_witnesses: HashMap::new(),
            agent_logs: HashMap::new(),
            agents: HashMap::new(),
            agent_reuse_bindings: HashMap::new(),
            sandboxes: HashMap::new(),
            sandbox_sessions: BTreeMap::new(),
            workspaces: HashMap::new(),
            worktrees: HashMap::new(),
        }
    }
}
