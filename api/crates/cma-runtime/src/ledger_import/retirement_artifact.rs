//! Verify detached archive bytes against an independently retained ready hash.
//! This is a read-only artifact check, never a source-deactivation receipt.
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde::Deserialize;

use super::{changed, invalid, io::Directory, retirement, Budget, Limits};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use cma_runtime::enforcement::{exact_bytes, lower_hex};
use cma_runtime::retirement_stage_rules::{
    artifact_canonical_id, artifact_directory_allowed, artifact_file_length_allowed,
    artifact_file_unchanged, retirement_private_directory, retirement_ready_headers,
    retirement_summary_allowed, ArtifactDirectory, ArtifactSizedFile, Summary as ObservedSummary,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    format: String,
    archive_id: String,
    summary: Summary,
}

#[derive(Deserialize)]
struct Summary {
    format: String,
    admission: String,
    writer_exclusion: String,
    source_mutated: bool,
    source_deactivated: bool,
    apply_authority: bool,
    api_snapshot_sha256: String,
    plan_sha256: String,
    database_sha256: String,
    candidate_resource_groups: u64,
    candidate_journal_files: u64,
    candidate_authority_files: u64,
    archived_records: u64,
    archived_bytes: u64,
}

// formal: core — Check the detached manifest, ordered directory entries and exact retained artifact observations. | retirement_stage_rules::retirement_summary_allowed
pub(super) fn verify(
    config: &RuntimeConfig,
    path: &Path,
    expected: &str,
) -> Result<serde_json::Value> {
    if !digest(expected) {
        return Err(invalid());
    }
    let directory = Directory::open(path)?;
    private(&directory)?;
    let original_directory = directory.identity()?;
    let mut budget = Budget::new(Limits::default());
    let envelope = directory.names(&mut budget)?;
    let names = [0, 1, 2].map(|index| envelope.get(index).map(|name| name.as_bytes()));
    if !artifact_directory_allowed(ArtifactDirectory::Envelope, envelope.len(), names) {
        return Err(invalid());
    }
    if !directory.file_identity("ready.json")?.sealed_file()
        || !directory.file_identity("observation.json")?.sealed_file()
    {
        return Err(invalid());
    }
    let (ready, hash): (Ready, _) =
        directory.deserialize("ready.json", 24 * 1024 * 1024, &mut budget)?;
    if !retirement_ready_headers(
        hash.as_bytes(),
        expected.as_bytes(),
        ready.format.as_bytes(),
    ) {
        return Err(changed());
    }
    let canonical = uuid::Uuid::parse_str(&ready.archive_id)
        .ok()
        .map(|id| id.to_string());
    if !artifact_canonical_id(
        ready.archive_id.as_bytes(),
        canonical.as_deref().map(str::as_bytes),
    ) {
        return Err(changed());
    }
    let summary = ready.summary;
    let observed = ObservedSummary {
        format: summary.format.as_bytes(),
        admission: summary.admission.as_bytes(),
        writer_exclusion: summary.writer_exclusion.as_bytes(),
        source_mutated: summary.source_mutated,
        source_deactivated: summary.source_deactivated,
        apply_authority: summary.apply_authority,
        plan_sha256: summary.plan_sha256.as_bytes(),
        database_sha256: summary.database_sha256.as_bytes(),
        archived_records: summary.archived_records,
        archived_bytes: summary.archived_bytes,
        candidate_groups: summary.candidate_resource_groups,
        journal_files: summary.candidate_journal_files,
        authority_files: summary.candidate_authority_files,
    };
    let limits = Limits::default();
    if !retirement_summary_allowed(observed, limits.entries as u64, limits.bytes) {
        return Err(invalid());
    }
    let (_, observation_bytes) = retirement::observation(
        config,
        &path.join("observation.json"),
        &summary.api_snapshot_sha256,
        &mut budget,
    )?;
    // Require the pinned observation through the original directory descriptor
    // too, so replacing the visible directory cannot mix two artifacts.
    let (_, pinned_bytes) = directory.read("observation.json", 4 * 1024 * 1024, &mut budget)?;
    if !exact_bytes(&observation_bytes, &pinned_bytes) {
        return Err(changed());
    }
    let database = directory.child("database")?.ok_or_else(invalid)?;
    private(&database)?;
    let database_identity = database.identity()?;
    let entries = database.names(&mut budget)?;
    let names = [0, 1, 2].map(|index| entries.get(index).map(|name| name.as_bytes()));
    if !artifact_directory_allowed(ArtifactDirectory::Database, entries.len(), names)
        || !artifact_file_length_allowed(
            ArtifactSizedFile::WriterLock,
            database.file_identity("writer.lock")?.bytes,
            crate::ledger_storage::reserve::BYTES,
        )
        || !artifact_file_length_allowed(
            ArtifactSizedFile::EmergencyReserve,
            database.file_identity("emergency.reserve")?.bytes,
            crate::ledger_storage::reserve::BYTES,
        )
        || !exact_bytes(
            database
                .hash_file(
                    "ledger.sqlite3",
                    u64::from(super::stage::PAGES) * 4096,
                    &mut budget,
                )?
                .as_bytes(),
            summary.database_sha256.as_bytes(),
        )
    {
        return Err(changed());
    }
    if !artifact_file_unchanged(
        original_directory.observed(),
        directory.identity()?.observed(),
    ) || !artifact_file_unchanged(
        original_directory.observed(),
        Directory::open(path)?.identity()?.observed(),
    ) || !artifact_file_unchanged(
        database_identity.observed(),
        directory
            .child("database")?
            .ok_or_else(changed)?
            .identity()?
            .observed(),
    ) {
        return Err(changed());
    }
    // Never echo arbitrary fields from a supplied artifact, even when pinned.
    Ok(serde_json::json!({
        "format": "runtime-ledger-retirement-archive-verification-v1",
        "ready_sha256": expected,
        "database_sha256": summary.database_sha256,
        "plan_sha256": summary.plan_sha256,
        "api_snapshot_sha256": summary.api_snapshot_sha256,
        "archived_records": summary.archived_records,
        "archived_bytes": summary.archived_bytes,
        "candidate_resource_groups": summary.candidate_resource_groups,
        "admission": "retirement_held",
        "source_deactivated": false,
        "apply_authority": false,
    }))
}

// formal: core — Require the exact lowercase 64-digit representation. | enforcement::lower_hex
fn digest(value: &str) -> bool {
    lower_hex(value.as_bytes(), 64)
}

// formal: core — Verify mode and ownership on the observed directory descriptor. | retirement_stage_rules::retirement_private_directory
fn private(directory: &Directory) -> Result<()> {
    let metadata = directory.0.metadata().map_err(|_| invalid())?;
    if !retirement_private_directory(metadata.mode(), metadata.uid(), unsafe { libc::geteuid() }) {
        return Err(invalid());
    }
    Ok(())
}
