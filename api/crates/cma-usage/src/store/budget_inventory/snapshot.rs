use super::{digest, projection, Limits, ReadPorts, Result, INVALID, LIMIT, READ, TURN_COLLECTION};
use crate::{
    inventory_budget::{charge_row, scan_progress, ScanProgress},
    inventory_snapshot_rules::{inventory_scan_row, inventory_turn_key_allowed, InventoryScanRow},
};
use mongodb::{
    bson::{doc, Document},
    options::{Collation, CollectionOptions, Hint, ReadConcern},
    ClientSession, Database,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};

pub struct Scan {
    pub selected: usize,
    pub settled: usize,
    pub rows: Vec<Value>,
    pub outcomes: BTreeMap<&'static str, usize>,
    pub source_sha256: String,
}

struct Budget {
    source_bytes: usize,
    output_bytes: usize,
    hash: Sha256,
}
impl Budget {
    // formal: core — Charge the exact BSON byte count before feeding the original framed bytes to SHA-256. | inventory_budget::charge_row
    fn source(
        &mut self,
        name: &str,
        id: &str,
        document: Option<&Document>,
        limits: Limits,
    ) -> Result<String> {
        let bytes = document
            .map(mongodb::bson::serialize_to_vec)
            .transpose()
            .map_err(|_| INVALID)?
            .unwrap_or_default();
        self.source_bytes =
            charge_row(self.source_bytes, bytes.len(), limits.source_bytes).ok_or(LIMIT)?;
        for part in [name.as_bytes(), id.as_bytes(), &bytes] {
            self.hash.update((part.len() as u64).to_be_bytes());
            self.hash.update(part);
        }
        Ok(digest(&bytes))
    }
}

// formal: core — Follow the proved scan progress after MongoDB returns rows or EOF, using the original session, collation and page hook. | inventory_budget::scan_progress
pub async fn read(
    database: &Database,
    session: &mut ClientSession,
    limits: Limits,
    ports: ReadPorts<'_>,
) -> Result<Scan> {
    let collection = |name| {
        database.collection_with_options::<Document>(
            name,
            CollectionOptions::builder()
                .read_concern(ReadConcern::snapshot())
                .build(),
        )
    };
    let mut cursor = collection(TURN_COLLECTION)
        .find(doc! {"_id": {"$gte": "turn:", "$lt": "turn;"}})
        .sort(doc! {"_id": 1})
        .collation(Collation::builder().locale("simple").build())
        .hint(Hint::Name("_id_".into()))
        .batch_size(limits.page_size)
        .max_time(Duration::from_secs(5))
        .session(&mut *session)
        .await
        .map_err(|_| READ)?;
    let mut scan = Scan {
        selected: 0,
        settled: 0,
        rows: Vec::new(),
        outcomes: BTreeMap::new(),
        source_sha256: String::new(),
    };
    let mut budget = Budget {
        source_bytes: 0,
        output_bytes: 0,
        hash: Sha256::new(),
    };
    let mut last: Option<String> = None;
    for page in 0..limits.pages {
        let mut eof = false;
        for _ in 0..limits.page_size {
            let Some(document) = cursor.next(&mut *session).await else {
                eof = true;
                break;
            };
            let document = document.map_err(|_| READ)?;
            scan.selected = charge_row(scan.selected, 1, limits.rows).ok_or(LIMIT)?;
            let id = document.get_str("_id").map_err(|_| INVALID)?;
            if !inventory_turn_key_allowed(id.as_bytes(), last.as_deref().map(str::as_bytes)) {
                return Err(INVALID);
            }
            let source = budget.source(TURN_COLLECTION, id, Some(&document), limits)?;
            let saved = (ports.decode_parent)(&document).ok_or(INVALID)?;
            last = Some(id.to_owned());
            match inventory_scan_row(saved.reservation.settled, scan.settled) {
                InventoryScanRow::Settled(count) => {
                    scan.settled = count;
                    continue;
                }
                InventoryScanRow::ReadAgent => {}
                InventoryScanRow::Limit => return Err(LIMIT),
            }
            let agent = collection("agents")
                .find_one(doc! {"_id": saved.agent_id.as_str()})
                .collation(Collation::builder().locale("simple").build())
                .hint(Hint::Name("_id_".into()))
                .max_time(Duration::from_secs(5))
                .session(&mut *session)
                .await
                .map_err(|_| READ)?;
            let agent_source =
                budget.source("agents", saved.agent_id.as_str(), agent.as_ref(), limits)?;
            let (outcome, observed) = projection::linkage(
                &saved,
                agent.as_ref(),
                ports.quarantine_field,
                ports.decode_agent,
            );
            let row = json!({"key": id, "saved": projection::exact_saved(&saved)?,
                "linkage": outcome, "agent": observed, "record_sha256": source,
                "agent_record_sha256": agent_source});
            let row_bytes = serde_json::to_vec(&row).map_err(|_| INVALID)?.len();
            budget.output_bytes =
                charge_row(budget.output_bytes, row_bytes, limits.output_bytes).ok_or(LIMIT)?;
            *scan.outcomes.entry(outcome).or_default() += 1;
            scan.rows.push(row);
        }
        #[cfg(feature = "test-support")]
        if let Some(hook) = ports.after_page {
            hook.after_page(page + 1).await?;
        }
        match scan_progress(eof, page + 1, limits.pages) {
            ScanProgress::Continue => {}
            ScanProgress::Limit => return Err(LIMIT),
            ScanProgress::Complete => {
                scan.source_sha256 = format!("{:x}", budget.hash.finalize());
                return Ok(scan);
            }
        }
    }
    Err(LIMIT)
}
