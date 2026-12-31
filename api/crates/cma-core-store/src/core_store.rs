use mongodb::{bson::Document, Collection, Database};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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

    // formal: no decision — Borrow the retained database handle.
    pub(crate) fn database(&self) -> &Database {
        &self.database
    }

    // formal: no decision — Construct the existing majority handle for operation claims.
    pub(crate) fn operation_rows(&self) -> Collection<crate::operation_claims::OperationDoc> {
        cma_kit_mongo::majority_collection(&self.database, crate::operation_claims::OPERATIONS)
    }

    // formal: blocked — Construct the existing majority handle for the retained Agent operations. | MongoDB driver handle | The Kit constructor receives the fixed collection name. | sandbox_collections::keeps_original_collection_order_and_owner_names
    pub(crate) fn lifecycle_operation_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, "agent_lifecycle_operations")
    }

    // formal: blocked — Construct the existing majority handle for capacity recovery work. | MongoDB driver handle | The Kit constructor receives the fixed collection name. | sandbox_collections::keeps_original_collection_order_and_owner_names
    pub(crate) fn capacity_recovery_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(
            &self.database,
            crate::agent_capacity_recovery::COLLECTION,
        )
    }

    // formal: no decision — Construct the database's default handle for raw operation claim rows.
    pub(crate) fn operation_documents(&self) -> Collection<Document> {
        self.database
            .collection(crate::operation_claims::OPERATIONS)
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

    // formal: blocked — Construct the existing majority handle for the reuse bindings of Agent admissions. | MongoDB driver handle | The Kit constructor receives the fixed collection name. | sandbox_collections::keeps_original_collection_order_and_owner_names
    pub(crate) fn reuse_binding_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, "agent_reuse_bindings")
    }

    // formal: blocked — Construct the existing majority handle for the read custody of Agents. | MongoDB driver handle | The Kit constructor receives the fixed collection name. | observation_acquisition::a_first_lease_starts_empty
    pub(crate) fn observation_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(
            &self.database,
            crate::agent_observation_lease::COLLECTION,
        )
    }

    // formal: blocked — Construct the majority handle for a collection that the application names. | MongoDB driver handle | The Kit constructor receives the name unchanged. | observation_acquisition::a_takeover_fences_both_members
    pub(crate) fn named_rows(&self, name: &str) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, name)
    }

    // formal: no decision — Construct the existing majority handle for owned Agent log rows.
    pub(crate) fn agent_log_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, "agent_log")
    }

    // formal: no decision — Construct the existing majority handle for Sandbox colour palettes.
    pub(crate) fn sandbox_color_rows(&self) -> Collection<crate::sandbox_colors::Palette> {
        cma_kit_mongo::majority_collection(&self.database, crate::sandbox_colors::COLLECTION)
    }

    // formal: no decision — Construct the existing majority handle for owned Sandbox rows.
    pub(crate) fn sandboxes(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, SANDBOXES)
    }

    // formal: no decision — Construct the existing majority handle for owned Workspace rows.
    pub(crate) fn workspaces(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, WORKSPACES)
    }

    // formal: no decision — Construct the existing majority handle for owned Sandbox session rows.
    pub(crate) fn sandbox_sessions(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, SANDBOX_SESSIONS)
    }

    // formal: no decision — Construct the existing majority handle for owned Sandbox control rows.
    pub(crate) fn sandbox_controls(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, SANDBOX_CONTROLS)
    }

    // formal: no decision — Construct the existing majority handle for owned Sandbox event rows.
    pub(crate) fn sandbox_events(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, SANDBOX_EVENTS)
    }

    // formal: blocked — Construct the existing majority handle for Workspace rows. | MongoDB driver handle | The Kit constructor receives the fixed collection name. | sandbox_collections::keeps_original_collection_order_and_owner_names
    pub(crate) fn workspace_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, WORKSPACES)
    }

    // formal: no decision — Construct the existing majority handle for Worktree rows.
    pub(crate) fn worktree_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, WORKTREES)
    }

    // formal: no decision — Construct the existing default handle for the tombstone write.
    pub(crate) fn bridge_allocations(&self) -> Collection<Document> {
        self.database.collection(BRIDGE_ALLOCATIONS)
    }

    // formal: no decision — Construct the existing majority handle for the reuse read.
    pub(crate) fn majority_bridge_allocations(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, BRIDGE_ALLOCATIONS)
    }

    // formal: no decision — Construct the existing default handle for retained references.
    pub(crate) fn channel_history_references(&self) -> Collection<Document> {
        self.database.collection("channel_history_references")
    }

    // formal: no decision — Construct the existing majority handle for feedback rows.
    pub(crate) fn message_feedback_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, crate::message_feedback::COLLECTION)
    }

    // formal: no decision — Construct the existing majority handle for suggestion rows.
    pub(crate) fn suggestion_rows(&self) -> Collection<Document> {
        cma_kit_mongo::majority_collection(&self.database, crate::suggestions::COLLECTION)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENTS: &str = "agents";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOXES: &str = "sandboxes";
pub const WORKSPACES: &str = "workspaces";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_SESSIONS: &str = "sandbox_sessions";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SANDBOX_EVENTS: &str = "sandbox_events";
const SANDBOX_CONTROLS: &str = "sandbox_controls";
pub(crate) const WORKTREES: &str = "worktrees";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_COMMANDS: &str = "agent_commands";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_COMMAND_ORDERS: &str = "agent_command_orders";
const BRIDGE_ALLOCATIONS: &str = "bridge_allocations";
