//! Explicit observation of retained turn records, without accounting mutations.
use super::{digest, read, Limits, ReadPorts, Result, INVALID, LIMIT, READ};
use crate::{
    inventory_budget::charge_row,
    inventory_driver_rules::{
        inventory_limits_admitted, inventory_scope_matches, inventory_unresolved_count,
        InventoryLimits,
    },
};
use mongodb::{Client, Database};
use serde_json::json;
use std::collections::BTreeMap;

pub struct CompleteInventory {
    bytes: Vec<u8>,
    selected: usize,
    settled: usize,
    unresolved: usize,
    outcomes: BTreeMap<&'static str, usize>,
}

impl CompleteInventory {
    // formal: core — Store the exact unresolved count before a completed artifact can reach the publisher. | inventory_driver_rules::inventory_unresolved_count
    pub fn new(
        bytes: Vec<u8>,
        selected: usize,
        settled: usize,
        outcomes: BTreeMap<&'static str, usize>,
    ) -> Result<Self> {
        let unresolved = inventory_unresolved_count(selected, settled).ok_or(INVALID)?;
        Ok(Self {
            bytes,
            selected,
            settled,
            unresolved,
            outcomes,
        })
    }

    // formal: no decision — Borrow the completed artifact bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    // formal: no decision — Read the retained selected count.
    pub fn selected(&self) -> usize {
        self.selected
    }

    // formal: no decision — Read the retained settled count.
    pub fn settled(&self) -> usize {
        self.settled
    }

    // formal: no decision — Borrow the retained linkage counts.
    pub fn outcomes(&self) -> &BTreeMap<&'static str, usize> {
        &self.outcomes
    }

    // formal: blocked — Serialize the original receipt fields with serde_json after the count has passed inventory_unresolved_count. | retained_inventory_receipt_keeps_counts_without_disclosing_record_bytes
    pub fn receipt(&self) -> String {
        json!({
            "format": "turn-budget-inventory-receipt-v1",
            "artifact_sha256": digest(&self.bytes),
            "selected": self.selected, "settled": self.settled,
            "unresolved": self.unresolved, "linkages": self.outcomes,
            "database_writes": false, "recovery_authorized": false,
        })
        .to_string()
    }
}

#[async_trait::async_trait]
pub trait InventoryScope: Send + Sync {
    async fn verify(&self, database: &Database) -> Result<()>;
    async fn scope(&self, database: &Database) -> Result<String>;
}

pub struct ObservationPorts<'a> {
    pub authority: &'a dyn InventoryScope,
    pub now: fn() -> String,
    pub read: ReadPorts<'a>,
}

// formal: core — Keep the original MongoDB snapshot and authority checks around the proved scope comparison. | inventory_driver_rules::inventory_scope_matches
pub async fn observe(
    client: &Client,
    database: &Database,
    limits: Limits,
    ports: ObservationPorts<'_>,
) -> Result<CompleteInventory> {
    if !inventory_limits_admitted(&InventoryLimits {
        page_size: limits.page_size,
        rows: limits.rows,
        pages: limits.pages,
        source_bytes: limits.source_bytes,
        output_bytes: limits.output_bytes,
        timeout_ns: limits.timeout.as_nanos(),
    }) {
        return Err(LIMIT);
    }
    tokio::time::timeout(limits.timeout, async {
        ports.authority.verify(database).await?;
        let scope = ports.authority.scope(database).await?;
        let mut session = client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| READ)?;
        let started = (ports.now)();
        let scan = read(database, &mut session, limits, ports.read).await?;
        let cut = session.snapshot_time().ok_or(READ)?;
        if !inventory_scope_matches(&scope, &ports.authority.scope(database).await?) {
            return Err("turn_inventory_scope_changed");
        }
        ports.authority.verify(database).await?;
        let session_bytes = mongodb::bson::serialize_to_vec(session.id()).map_err(|_| READ)?;
        let payload = json!({
            "format": "turn-budget-inventory-v1", "source_kind": "mongo_snapshot",
            "observed_start": started, "observed_end": (ports.now)(),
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
        charge_row(0, bytes.len(), limits.output_bytes).ok_or(LIMIT)?;
        CompleteInventory::new(bytes, scan.selected, scan.settled, scan.outcomes)
    })
    .await
    .map_err(|_| "turn_inventory_timeout")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_inventory_receipt_keeps_counts_without_disclosing_record_bytes() {
        let report = CompleteInventory::new(
            b"private-record".to_vec(),
            3,
            2,
            BTreeMap::from([("agent_missing", 1)]),
        )
        .unwrap();
        let receipt = report.receipt();
        assert!(!receipt.contains("private-record"));
        let value: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        assert_eq!(value["artifact_sha256"], digest(report.bytes()));
        assert_eq!(value["selected"], 3);
        assert_eq!(value["settled"], 2);
        assert_eq!(value["unresolved"], 1);
        assert_eq!(value["linkages"]["agent_missing"], 1);
        assert_eq!(value["database_writes"], false);
        assert_eq!(value["recovery_authorized"], false);
        assert!(matches!(
            CompleteInventory::new(vec![], 1, 2, BTreeMap::new()),
            Err(INVALID)
        ));
    }
}
