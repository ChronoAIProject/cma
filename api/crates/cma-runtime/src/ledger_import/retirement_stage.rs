//! Build a detached retirement archive from a pinned byte backup and API
//! observation. Every group stays pending; no active source or format is changed.
use std::path::Path;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::inventory::{Inventory, Kind};
use super::plan_io::Archive as Output;
use super::{changed, invalid, retirement, sealed, Budget, Limits};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::retirement_archive::{Archive, GroupProof, SourceRecord};
use cma_runtime::retirement_stage_rules::{
    artifact_file_unchanged, retirement_close_result, retirement_identity_fields,
    retirement_receipt_total, retirement_source, retirement_source_kind,
    stage_database_pair_unchanged, SourceKind,
};

pub(super) struct Input<'a> {
    pub(super) plan: &'a Path,
    pub(super) plan_sha256: &'a str,
    pub(super) observation: &'a Path,
    pub(super) observation_sha256: &'a str,
}

#[derive(Clone, Copy)]
pub(super) enum Boundary {
    Copy,
    Closed,
    Ready,
}

// formal: no decision — Forward the stage inputs with the fixed boundary callback.
pub(super) async fn create(
    config: RuntimeConfig,
    input: Input<'_>,
    destination: &Path,
) -> Result<serde_json::Value> {
    create_checked(config, input, destination, |_| Ok(())).await
}

// formal: core — Accumulate pending archive receipts, close the archive, and verify the retained identity before publication. | retirement_stage_rules::retirement_receipt_total
pub(super) async fn create_checked(
    config: RuntimeConfig,
    input: Input<'_>,
    destination: &Path,
    mut boundary: impl FnMut(Boundary) -> Result<()>,
) -> Result<serde_json::Value> {
    let mut budget = Budget::new(Limits::default());
    let (snapshot, snapshot_bytes) = retirement::observation(
        &config,
        input.observation,
        input.observation_sha256,
        &mut budget,
    )?;
    let (plan, validated) = sealed::open_with_limits(
        &config,
        input.plan,
        input.plan_sha256,
        budget.remaining_limits()?,
    )?;
    drop(validated);
    let selection = retirement::analyze(
        &config,
        &snapshot,
        input.observation_sha256,
        &plan.inventory,
        &mut budget,
    )?;
    drop(snapshot);
    let output = Output::create_protected(&config, destination, Some(input.plan))?;
    output.bytes("observation.json", &snapshot_bytes)?;
    let database = output.database()?;
    let directory = Arc::new(database.0.try_clone().map_err(|_| invalid())?);
    let archive_id = archive_identity(&input).to_string();
    let archive = Archive::create_anchored(
        directory,
        config.clone(),
        archive_id.clone(),
        super::stage::PAGES,
    )
    .await?;
    let plan = Arc::new(plan);
    let budget = Arc::new(Mutex::new(budget));
    let initialized = async {
        let directory_identity = database.identity()?;
        let file_identity = database.file_identity("ledger.sqlite3")?;
        let mut records = 0_u64;
        let mut bytes = 0_u64;
        for (key, mut indexes) in selection.candidates {
            boundary(Boundary::Copy)?;
            indexes.sort_by_key(|index| ordering(&plan.inventory, *index));
            let mut source_hash = Sha256::new();
            for index in &indexes {
                source(
                    &plan.inventory,
                    *index,
                    &mut *budget.lock().map_err(|_| invalid())?,
                )?
                .hash_into(&mut source_hash);
            }
            let proof = GroupProof {
                key,
                source_sha256: format!("{:x}", source_hash.finalize()),
                observation_sha256: input.observation_sha256.into(),
                records: u32::try_from(indexes.len()).map_err(|_| invalid())?,
            };
            let retained_plan = Arc::clone(&plan);
            let retained_budget = Arc::clone(&budget);
            let receipt = archive
                .prepare(proof, move |row| {
                    let index = *indexes.get(row as usize).ok_or_else(invalid)?;
                    source(
                        &retained_plan.inventory,
                        index,
                        &mut *retained_budget.lock().map_err(|_| invalid())?,
                    )
                })
                .await?;
            (records, bytes) = retirement_receipt_total(
                records,
                bytes,
                receipt.complete,
                receipt.records,
                receipt.bytes,
            )
            .ok_or_else(invalid)?;
        }
        Ok((directory_identity, file_identity, records, bytes))
    }
    .await;
    let closed = archive.close().await;
    let (directory_identity, file_identity, records, bytes) =
        retirement_close_result(initialized, closed)?;
    boundary(Boundary::Closed)?;
    output.verify_database(&database)?;
    let mut budget = budget.lock().map_err(|_| invalid())?;
    for name in database.names(&mut budget)? {
        database.sync_file(&name)?;
    }
    database.0.sync_all().map_err(|_| invalid())?;
    let closed_directory = database.identity()?;
    let closed_file = database.file_identity("ledger.sqlite3")?;
    if !stage_database_pair_unchanged(
        [
            (directory_identity.device, directory_identity.inode),
            (file_identity.device, file_identity.inode),
        ],
        [
            (closed_directory.device, closed_directory.inode),
            (closed_file.device, closed_file.inode),
        ],
    ) {
        return Err(changed());
    }
    let database_sha256 = database.hash_file(
        "ledger.sqlite3",
        u64::from(super::stage::PAGES) * 4096,
        &mut budget,
    )?;
    // Recheck the retained backup, never the live source. Its independent seal
    // is still required for later restore and maintenance planning.
    sealed::open_with_limits(
        &config,
        input.plan,
        input.plan_sha256,
        budget.remaining_limits()?,
    )?;
    boundary(Boundary::Ready)?;
    output.verify_database(&database)?;
    if !artifact_file_unchanged(closed_directory.observed(), database.identity()?.observed())
        || !artifact_file_unchanged(
            closed_file.observed(),
            database.file_identity("ledger.sqlite3")?.observed(),
        )
    {
        return Err(changed());
    }
    let mut summary = selection.summary;
    summary["format"] = "runtime-ledger-retirement-archive-v1".into();
    summary["admission"] = "retirement_held".into();
    summary["writer_exclusion"] = "unproved".into();
    summary["plan_sha256"] = input.plan_sha256.into();
    summary["database_sha256"] = database_sha256.into();
    summary["archived_records"] = records.into();
    summary["archived_bytes"] = bytes.into();
    summary["source_deactivated"] = false.into();
    summary["stale_replay_protection"] = "archive_not_activated".into();
    let ready_sha256 = output.json(
        "ready.json",
        &serde_json::json!({
            "format": "runtime-ledger-retirement-archive-ready-v1",
            "archive_id": archive_id,
            "summary": summary,
        }),
    )?;
    summary["ready_sha256"] = ready_sha256.into();
    Ok(summary)
}

// formal: core — Hash the original seals in the proved identity order. | retirement_stage_rules::retirement_identity_fields
fn archive_identity(input: &Input<'_>) -> Uuid {
    // Both independent seals are checked before staging. They identify the
    // exact historical input pair even when it is reopened at another path.
    let mut identity = Sha256::new();
    for part in retirement_identity_fields(
        input.plan_sha256.as_bytes(),
        input.observation_sha256.as_bytes(),
    ) {
        identity.update(part);
    }
    Uuid::new_v5(&Uuid::NAMESPACE_OID, &identity.finalize())
}

// formal: core — Project the source scope, canonical kind and original name into its sort key. | retirement_stage_rules::retirement_source_kind
fn ordering(inventory: &Inventory, index: usize) -> (u64, u8, &str) {
    let entry = &inventory.entries[index];
    let root = &inventory.roots[entry.directory];
    (root.scope, kind(root.kind), &entry.name)
}

// formal: no decision — Project each inventory kind to its matching tag.
fn source_kind(value: Kind) -> SourceKind {
    match value {
        Kind::Journal => SourceKind::Journal,
        Kind::Authority => SourceKind::Authority,
        Kind::Workspace => SourceKind::Workspace,
        Kind::Installation => SourceKind::Installation,
        Kind::Ownership => SourceKind::Ownership,
    }
}

// formal: core — Map the observed inventory kind to the canonical ordering tag. | retirement_stage_rules::retirement_source_kind
fn kind(value: Kind) -> u8 {
    retirement_source_kind(source_kind(value))
}

// formal: core — Choose from the observed inventory kind and temporary status before reading the retained entry. | retirement_stage_rules::retirement_source
fn source(inventory: &Inventory, index: usize, budget: &mut Budget) -> Result<SourceRecord> {
    let entry = &inventory.entries[index];
    let root = &inventory.roots[entry.directory];
    let kind = retirement_source(source_kind(root.kind), entry.temporary).ok_or_else(invalid)?;
    let scope = root.scope;
    let name = &entry.name;
    Ok(SourceRecord {
        scope,
        kind,
        name: name.clone(),
        bytes: inventory.read(index, budget)?,
    })
}
