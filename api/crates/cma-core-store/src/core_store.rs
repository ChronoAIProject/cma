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
}

pub const AGENTS: &str = "agents";
pub const AGENT_COMMANDS: &str = "agent_commands";
pub const AGENT_COMMAND_ORDERS: &str = "agent_command_orders";
