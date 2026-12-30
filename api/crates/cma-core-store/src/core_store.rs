use mongodb::{bson::Document, Collection, Database};

/// MongoDB operations for the core Agent and Sandbox records.
#[derive(Clone)]
pub struct CoreStore {
    database: Database,
}

impl CoreStore {
    /// Use the database from the application or the current isolated client.
    // formal: no decision — Retain the supplied MongoDB database handle.
    pub fn new(database: Database) -> Self {
        Self { database }
    }

    // formal: no decision — Construct the existing majority handle for the owned command collection.
    pub(crate) fn command_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, AGENT_COMMANDS)
    }

    // formal: no decision — Construct the existing majority handle for the owned command lane collection.
    pub(crate) fn command_lanes(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, AGENT_COMMAND_ORDERS)
    }

    // formal: no decision — Construct the existing majority handle for the owned Agent collection.
    pub(crate) fn agents(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, AGENTS)
    }

    // formal: no decision — Construct the existing majority handle for Worktree rows.
    #[allow(dead_code, reason = "The Worktree CRUD migration supplies the caller.")]
    pub(crate) fn worktree_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, "worktrees")
    }

    // formal: no decision — Construct the existing default handle for the tombstone write.
    #[allow(dead_code, reason = "Used by the incoming legacy history move.")]
    pub(crate) fn bridge_allocations(&self) -> Collection<Document> {
        self.database.collection(BRIDGE_ALLOCATIONS)
    }

    // formal: no decision — Construct the existing majority handle for the reuse read.
    #[allow(dead_code, reason = "Used by the incoming legacy reuse move.")]
    pub(crate) fn majority_bridge_allocations(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, BRIDGE_ALLOCATIONS)
    }

    // formal: no decision — Construct the existing default handle for retained references.
    #[allow(dead_code, reason = "Used by the incoming legacy history move.")]
    pub(crate) fn channel_history_references(&self) -> Collection<Document> {
        self.database.collection("channel_history_references")
    }

    // formal: no decision — Construct the existing majority handle for feedback rows.
    #[allow(dead_code, reason = "Used by the incoming message feedback move.")]
    pub(crate) fn message_feedback_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, "agent_message_feedback")
    }
}

pub const AGENTS: &str = "agents";
pub const AGENT_COMMANDS: &str = "agent_commands";
pub const AGENT_COMMAND_ORDERS: &str = "agent_command_orders";
const BRIDGE_ALLOCATIONS: &str = "bridge_allocations";
