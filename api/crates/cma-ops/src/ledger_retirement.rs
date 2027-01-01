//! Bounded, read-only runtime retirement observation and private output publication.
use crate::decisions::{ledger_truncate, LedgerWrite};
use crate::ledger_read_rules::{
    ledger_charge_bytes, ledger_digest_frame, ledger_next_dependency, LedgerByteCharge,
};
use crate::ledger_retirement_rules::{
    retirement_agent, retirement_child_query, retirement_effects, retirement_evidence_start,
    retirement_output_path, retirement_output_size, retirement_sandbox_query, retirement_summary,
    RetirementEffects, RetirementScope,
};
use cma_runtime_wire::runtime_ledger_retirement::{
    RuntimeLedgerRetirementSnapshot, MAX_LEDGER_RETIREMENT_RESOURCES,
    MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES,
};
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client, ClientSession, Database,
};
use sha2::{Digest, Sha256};
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::Path, time::Duration};

pub type Result<T> = std::result::Result<T, &'static str>;
pub const INVALID: &str = "runtime ledger retirement observation is unavailable or inconsistent";
const OUTPUT: &str = "runtime ledger retirement observation output could not be published";
const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// The application retains its database scope, transaction and typed hierarchy.
#[async_trait::async_trait]
pub trait LedgerRetirementBackend: Sync {
    fn bind_client(&self, options: &mut ClientOptions, database: &str);
    async fn verify_scope(&self, database: &Database, authority: MongoAuthorityMode) -> Result<()>;
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        sandbox: &str,
    ) -> Result<RuntimeLedgerRetirementSnapshot>;
}

// formal: core — Read destination properties for retirement_output_path; Tokio and Mongo apply retirement_effects before retirement_output_size and retirement_summary govern publication. | ledger_retirement_rules::retirement_output_path
pub async fn command(
    backend: &impl LedgerRetirementBackend,
    sandbox: &str,
    destination: &Path,
) -> Result<()> {
    if !retirement_output_path(destination.is_absolute(), destination.file_name().is_some()) {
        return Err(OUTPUT);
    }
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| INVALID)?;
    let database = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| INVALID)?;
    let mode = std::env::var("CHRONO_MONGODB_AUTHORITY_MODE").ok();
    let authority = MongoAuthorityMode::parse(mode.as_deref()).map_err(|_| INVALID)?;
    let effects = retirement_effects();
    let snapshot = tokio::time::timeout(
        Duration::from_secs(effects.observation_timeout_secs),
        async {
            let mut options = ClientOptions::parse(uri).await.map_err(|_| INVALID)?;
            backend.bind_client(&mut options, &database);
            let client = Client::with_options(options).map_err(|_| INVALID)?;
            let database = client.database(&database);
            backend.verify_scope(&database, authority).await?;
            backend.observe(&client, &database, sandbox).await
        },
    )
    .await
    .map_err(|_| INVALID)??;
    let bytes = serde_json::to_vec(&snapshot).map_err(|_| OUTPUT)?;
    if !retirement_output_size(bytes.len(), MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES) {
        return Err(OUTPUT);
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    publish(destination, &bytes, effects)?;
    let summary = retirement_summary(
        digest,
        snapshot.source_sha256,
        snapshot.agents_observed,
        snapshot.worktrees_observed,
        snapshot.deleted_agents.len(),
        snapshot.removed_worktrees.len(),
    );
    println!(
        "{}",
        serde_json::json!({
            "format": summary.format,
            "snapshot_sha256": summary.digest,
            "source_sha256": summary.source_digest,
            "agents_observed": summary.agents,
            "worktrees_observed": summary.worktrees,
            "settled_deleted_agents": summary.deleted_agents,
            "settled_removed_worktrees": summary.removed_worktrees,
            "apply_authority": summary.apply_authority,
            "quiescence_verified": summary.quiescence_verified,
        })
    );
    Ok(())
}

// formal: core — BSON exposes raw quarantine-marker presence to retirement_agent before the application decodes an Agent. | ledger_retirement_rules::retirement_agent
pub fn agent_observable(document: &Document, quarantine_field: &str) -> bool {
    retirement_agent(document.contains_key(quarantine_field))
}

pub struct Evidence {
    digest: Sha256,
    bytes: usize,
}

impl Default for Evidence {
    // formal: core — SHA-256 supplies the fresh hasher, which retirement_evidence_start retains with a zero charged-byte count. | ledger_retirement_rules::retirement_evidence_start
    fn default() -> Self {
        let (digest, bytes) = retirement_evidence_start(Sha256::new());
        Self { digest, bytes }
    }
}

impl Evidence {
    // formal: no decision — Return the original accumulated hasher for finalization.
    pub fn into_digest(self) -> Sha256 {
        self.digest
    }

    // formal: core — BSON serialization supplies the bytes to ledger_charge_bytes and ledger_digest_frame before SHA-256 consumes the exact frame. | ledger_read_rules::ledger_charge_bytes
    fn record(&mut self, collection: &str, document: &Document) -> Result<()> {
        let bytes = mongodb::bson::serialize_to_vec(document).map_err(|_| INVALID)?;
        match ledger_charge_bytes(self.bytes, bytes.len(), MAX_SOURCE_BYTES) {
            LedgerByteCharge::Overflow => return Err(INVALID),
            LedgerByteCharge::OverLimit(total) => {
                self.bytes = total;
                return Err(INVALID);
            }
            LedgerByteCharge::Charged(total) => self.bytes = total,
        }
        for (length, field) in ledger_digest_frame(collection.as_bytes(), &bytes) {
            self.digest.update(length.to_be_bytes());
            self.digest.update(field);
        }
        Ok(())
    }

    // formal: core — MongoDB reads the original Sandbox using retirement_sandbox_query in the supplied session. | ledger_retirement_rules::retirement_sandbox_query
    pub async fn sandbox(
        &mut self,
        database: &Database,
        sandbox: &str,
        session: &mut ClientSession,
    ) -> Result<Document> {
        let plan = retirement_sandbox_query(sandbox);
        let mut filter = Document::new();
        filter.insert(plan.key, plan.value);
        let document = database
            .collection::<Document>(plan.collection)
            .find_one(filter)
            .max_time(Duration::from_secs(plan.max_seconds))
            .session(session)
            .await
            .map_err(|_| INVALID)?
            .ok_or(INVALID)?;
        self.record(plan.collection, &document)?;
        Ok(document)
    }

    // formal: core — MongoDB and the caller's decoder consume retirement_child_query and check ledger_next_dependency before reading each returned row. | ledger_retirement_rules::retirement_child_query
    pub async fn children<T, E>(
        &mut self,
        database: &Database,
        sandbox: &str,
        scope: RetirementScope<'_>,
        session: &mut ClientSession,
        parse: fn(&Document) -> std::result::Result<T, E>,
    ) -> Result<Vec<T>> {
        let capacity = MAX_LEDGER_RETIREMENT_RESOURCES as u32;
        let plan = retirement_child_query(sandbox, scope, capacity);
        // Read both Sandbox fields and then each supplied parent field. A
        // corrupt Sandbox projection cannot hide an otherwise retained child.
        let mut terms = Vec::new();
        for key in plan.sandbox_keys {
            let mut term = Document::new();
            term.insert(key, plan.sandbox);
            terms.push(term);
        }
        if let Some(parent) = plan.parent {
            for key in parent.keys {
                let mut term = Document::new();
                term.insert(key, doc! {"$in": parent.ids});
                terms.push(term);
            }
        }
        let mut sort = Document::new();
        sort.insert(plan.sort_key, plan.sort_direction);
        let mut cursor = database
            .collection::<Document>(plan.collection)
            .find(doc! {"$or": terms})
            .sort(sort)
            .limit(plan.limit)
            .max_time(Duration::from_secs(plan.max_seconds))
            .session(&mut *session)
            .await
            .map_err(|_| INVALID)?;
        let mut values = Vec::new();
        while cursor.advance(&mut *session).await.map_err(|_| INVALID)? {
            ledger_next_dependency(values.len(), capacity).ok_or(INVALID)?;
            let document = cursor.deserialize_current().map_err(|_| INVALID)?;
            self.record(plan.collection, &document)?;
            values.push(parse(&document).map_err(|_| INVALID)?);
        }
        Ok(values)
    }
}

// formal: core — The filesystem applies the ordered retirement_effects and ledger_truncate selects failure cleanup without unlinking the name. | decisions::ledger_truncate
fn publish(path: &Path, bytes: &[u8], effects: RetirementEffects) -> Result<()> {
    let parent = path.parent().ok_or(OUTPUT)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(effects.create_new)
        .mode(effects.output_mode)
        .open(path)
        .map_err(|_| OUTPUT)?;
    for step in effects.writes {
        let result = match step {
            LedgerWrite::Bytes => file.write_all(bytes),
            LedgerWrite::FileSync => file.sync_all(),
            LedgerWrite::DirectorySync => {
                std::fs::File::open(parent).and_then(|dir| dir.sync_all())
            }
        };
        if ledger_truncate(result.is_err()) {
            let _ = file.set_len(effects.incomplete_length);
            let _ = file.sync_all();
            return Err(OUTPUT);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "ledger_retirement_tests.rs"]
mod tests;
