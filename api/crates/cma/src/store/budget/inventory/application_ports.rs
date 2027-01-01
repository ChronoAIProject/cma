//! Application ports for the read-only turn inventory.
mod authority;
#[cfg(test)]
mod certification_tests;
#[path = "cli_ports.rs"]
mod cli;
#[cfg(test)]
mod mongo_tests;
#[path = "observation_ports.rs"]
mod projection;
#[cfg(test)]
mod tests;

pub(crate) use cli::{command, is_command};
use cma_usage::budget_inventory::{
    digest, InventoryScope, ObservationPorts, PageHook, ReadPorts, Result,
};
#[cfg(test)]
use cma_usage::budget_inventory::{CompleteInventory, Limits, INVALID, LIMIT, READ};
#[cfg(test)]
use mongodb::Client;
use mongodb::{bson::Document, Database};
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use std::{collections::BTreeMap, time::Duration};

const COLLECTIONS: [&str; 2] = [super::COLLECTION, "agents"];

struct ApplicationScope;

#[async_trait::async_trait]
impl InventoryScope for ApplicationScope {
    // formal: blocked — Use the original MongoDB connectionStatus authority check before and after Usage's inventory_scope_matches rule. | empty_inventory_is_scoped_and_missing_collections_are_not_initialized
    async fn verify(&self, database: &Database) -> Result<()> {
        authority::verify(database).await
    }

    // formal: blocked — Read the original MongoDB collection identities used by Usage's inventory_scope_matches rule. | inventory_refuses_collection_replacement_and_incomplete_bounds
    async fn scope(&self, database: &Database) -> Result<String> {
        authority::scope(database).await
    }
}

// formal: blocked — Keep the canonical BSON parent decoder before the proved inventory_scan_row decides whether to read an Agent. | inventory_refuses_malformed_settled_rows_and_preserves_unknown_agents
fn decode_parent(row: &Document) -> Option<super::TurnRecord> {
    super::parent_view::read(row).ok()
}

// formal: no decision — Bind the original authority, clock and decoders to the observation.
fn observation_ports(after_page: Option<&dyn PageHook>) -> ObservationPorts<'_> {
    ObservationPorts {
        authority: &ApplicationScope,
        now: layer2_core::now_rfc3339,
        read: ReadPorts {
            decode_parent,
            decode_agent: projection::decode_agent,
            quarantine_field: crate::store::agent_log_integrity::QUARANTINE_FIELD,
            after_page,
        },
    }
}

#[cfg(test)]
async fn observe(
    client: &Client,
    database: &Database,
    limits: Limits,
    hook: &dyn PageHook,
) -> Result<CompleteInventory> {
    cma_usage::budget_inventory::observe(client, database, limits, observation_ports(Some(hook)))
        .await
}
