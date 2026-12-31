//! Reopen only an exact, independently pinned plan; never consult live sources.
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use cma_runtime::enforcement::lower_hex;
use cma_runtime::ledger_import_io::import_file_identity_matches;
use cma_runtime::ledger_import_seal::{
    PlanHeader, PlanOrigin, PlanPaths, SealHeader, seal_directory_count_matches,
    seal_directory_is_private, seal_header_matches, seal_inventory_matches,
    seal_metadata_names_match, seal_plan_header_matches, seal_plan_origin_matches,
    seal_plan_paths_match, seal_record_name_matches,
};

use super::io::Directory;
use super::plan::Plan;
use super::{Budget, Limits, changed, invalid, validation};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::paths::path_parts;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    format: String,
    admission: String,
    writer_exclusion: String,
    plan_sha256: String,
    inventory_sha256: String,
    files: usize,
}

pub(super) fn open(
    config: &RuntimeConfig,
    path: &Path,
    expected: &str,
) -> Result<(Plan, validation::Analysis)> {
    open_with_limits(config, path, expected, Limits::default())
}

// formal: core — Match the pinned plan and observe all required archive entries before reusing the verified inventory. | ledger_import_seal::seal_plan_header_matches
pub(super) fn open_with_limits(
    config: &RuntimeConfig,
    path: &Path,
    expected: &str,
    limits: Limits,
) -> Result<(Plan, validation::Analysis)> {
    if !lower_hex(expected.as_bytes(), 64) {
        return Err(invalid());
    }
    let directory = Directory::open(path)?;
    let metadata = directory.0.metadata().map_err(|_| invalid())?;
    if !seal_directory_is_private(metadata.uid(), unsafe { libc::geteuid() }, metadata.mode()) {
        return Err(invalid());
    }
    let identity = directory.identity()?;
    let mut budget = Budget::new(limits);
    let (seal, _): (Seal, _) = directory.deserialize("sealed.json", 4096, &mut budget)?;
    if !seal_header_matches(
        SealHeader {
            format: seal.format.as_bytes(),
            admission: seal.admission.as_bytes(),
            writer_exclusion: seal.writer_exclusion.as_bytes(),
            plan_digest: seal.plan_sha256.as_bytes(),
            files: seal.files,
        },
        expected.as_bytes(),
        Limits::default().entries,
    ) {
        return Err(invalid());
    }
    let (mut plan, hash): (Plan, _) =
        directory.deserialize("plan.json", 24 * 1024 * 1024, &mut budget)?;
    if !seal_plan_header_matches(
        PlanHeader {
            format: plan.format.as_bytes(),
            admission: plan.admission.as_bytes(),
            writer_exclusion: plan.writer_exclusion.as_bytes(),
            observed_digest: hash.as_bytes(),
        },
        expected.as_bytes(),
    ) || !seal_plan_origin_matches(
        PlanOrigin {
            sandbox: plan.sandbox.as_bytes(),
            home: plan.home_identity.as_deref().map(str::as_bytes),
            generation: plan.generation,
        },
        PlanOrigin {
            sandbox: config.sandbox_id.as_bytes(),
            home: config.home_identity.as_deref().map(str::as_bytes),
            generation: config.generation,
        },
    ) || !seal_plan_paths_match(
        PlanPaths {
            home: &path_parts(&plan.home_root),
            state: &path_parts(&plan.state_root),
            transfer: &path_parts(&plan.transfer_root),
        },
        PlanPaths {
            home: &path_parts(&config.home),
            state: &path_parts(&config.state_root),
            transfer: &path_parts(&config.checkpoint_root),
        },
    ) || !seal_inventory_matches(
        plan.inventory.digest.as_bytes(),
        plan.inventory.entries.len(),
        seal.inventory_sha256.as_bytes(),
        seal.files,
    ) {
        return Err(invalid());
    }
    // Count and validate every file, including otherwise ignored temporary
    // authority. Extra files, links and modifications cannot become a new plan.
    let names = directory.names(&mut budget)?;
    if !seal_directory_count_matches(names.len(), seal.files) {
        return Err(invalid());
    }
    for (index, name) in names.iter().take(seal.files).enumerate() {
        if !seal_record_name_matches(index, name.as_bytes()) {
            return Err(invalid());
        }
    }
    if !seal_metadata_names_match(
        names[seal.files].as_bytes(),
        names[seal.files + 1].as_bytes(),
    ) {
        return Err(invalid());
    }
    plan.inventory.archive = Some((path.into(), identity.clone()));
    let analysis = validation::analyze_budget(
        config,
        &plan.inventory,
        Budget::new(budget.remaining_limits()?),
    )?;
    if !import_file_identity_matches(&identity, &directory.identity()?)
        || !import_file_identity_matches(&identity, &Directory::open(path)?.identity()?)
    {
        return Err(changed());
    }
    Ok((plan, analysis))
}
