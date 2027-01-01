//! Explicit observation of retained turn records, without accounting mutations.
mod authority;
#[cfg(test)]
mod certification_tests;
mod cli;
#[cfg(test)]
mod mongo_tests;
#[path = "inventory/observation_ports.rs"]
mod projection;
#[cfg(test)]
mod tests;

pub(crate) use cli::{command, is_command};
#[cfg(test)]
use cma_usage::budget_inventory::PageHook;
use cma_usage::budget_inventory::{self, digest, Limits, ReadPorts, Result, INVALID, LIMIT, READ};
use mongodb::{Client, Database};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

const COLLECTIONS: [&str; 2] = [super::COLLECTION, "agents"];

pub(in crate::store) struct CompleteInventory {
    bytes: Vec<u8>,
    selected: usize,
    settled: usize,
    outcomes: BTreeMap<&'static str, usize>,
}

impl CompleteInventory {
    fn receipt(&self) -> String {
        json!({
            "format": "turn-budget-inventory-receipt-v1",
            "artifact_sha256": digest(&self.bytes),
            "selected": self.selected, "settled": self.settled,
            "unresolved": self.selected - self.settled, "linkages": self.outcomes,
            "database_writes": false, "recovery_authorized": false,
        })
        .to_string()
    }
}

pub(in crate::store) async fn observe(
    client: &Client,
    database: &Database,
    limits: Limits,
    #[cfg(test)] hook: &dyn PageHook,
) -> Result<CompleteInventory> {
    let max = Limits::default();
    if limits.page_size == 0
        || limits.page_size > max.page_size
        || limits.rows > max.rows
        || limits.pages > max.pages
        || limits.source_bytes > max.source_bytes
        || limits.output_bytes > max.output_bytes
        || limits.timeout > max.timeout
    {
        return Err(LIMIT);
    }
    tokio::time::timeout(limits.timeout, async {
        authority::verify(database).await?;
        let scope = authority::scope(database).await?;
        let mut session = client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| READ)?;
        let started = layer2_core::now_rfc3339();
        let scan = budget_inventory::read(
            database,
            &mut session,
            limits,
            ReadPorts {
                decode_parent: |row| super::parent_view::read(row).ok(),
                decode_agent: projection::decode_agent,
                quarantine_field: crate::store::agent_log_integrity::QUARANTINE_FIELD,
                #[cfg(test)]
                after_page: Some(hook),
                #[cfg(not(test))]
                after_page: None,
            },
        )
        .await?;
        let cut = session.snapshot_time().ok_or(READ)?;
        if authority::scope(database).await? != scope {
            return Err("turn_inventory_scope_changed");
        }
        authority::verify(database).await?;
        let session_bytes = mongodb::bson::serialize_to_vec(session.id()).map_err(|_| READ)?;
        let payload = json!({
            "format": "turn-budget-inventory-v1", "source_kind": "mongo_snapshot",
            "observed_start": started, "observed_end": layer2_core::now_rfc3339(),
            "snapshot": {"time": cut.time, "increment": cut.increment,
                "session_sha256": digest(&session_bytes), "scope_sha256": scope},
            "scope": "string_turn_keys_in_model_budget_reservations",
            "excluded": ["command_copies_and_unstarted_commands", "auxiliary_requests",
                "owner_and_platform_aggregates", "sandbox_funding", "external_liabilities",
                "records_outside_the_turn_key_namespace"],
            "eof": true, "selected": scan.selected, "settled": scan.settled,
            "unresolved": scan.rows, "linkages": scan.outcomes,
            "source_sha256": scan.source_sha256,
            "saved_integer_encoding": "decimal_strings",
            "database_writes": false, "recovery_authorized": false,
            "financial_reconciliation": "not_performed",
        });
        let bytes = serde_json::to_vec(&payload).map_err(|_| INVALID)?;
        if bytes.len() > limits.output_bytes {
            return Err(LIMIT);
        }
        Ok(CompleteInventory {
            bytes,
            selected: scan.selected,
            settled: scan.settled,
            outcomes: scan.outcomes,
        })
    })
    .await
    .map_err(|_| "turn_inventory_timeout")?
}
