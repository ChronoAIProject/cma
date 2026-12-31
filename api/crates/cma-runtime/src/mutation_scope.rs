//! Filesystem mutations outlive a runtime; Agent processes belong to one generation.

use std::path::{Path, PathBuf};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_journal::Subject;
use cma_runtime::journal_recovery::{home_scan, journal_directory, journal_generation};
use cma_runtime::mutation_subject::mutation_subject_operation;

// formal: core — Project the Home binding and operation kind to choose the journal generation. | journal_recovery::journal_generation
pub(crate) fn generation(config: &RuntimeConfig, subject: &Subject) -> Option<u64> {
    journal_generation(
        config.home_identity.as_deref(),
        mutation_subject_operation(subject.observed()),
        config.generation,
    )
}

// formal: core — Render the selected generation root or return the durable state root. | journal_recovery::journal_generation
pub(crate) fn root(config: &RuntimeConfig, subject: &Subject) -> PathBuf {
    match generation(config, subject) {
        Some(generation) => process_root(config, generation),
        None => config.state_root.clone(),
    }
}

// formal: core — Validate the bound Home and enumerate its durable and optional process roots. | journal_recovery::home_scan
pub(crate) fn roots(config: &RuntimeConfig) -> Result<Vec<PathBuf>> {
    crate::persistent_home::verify(config)?;
    let mut roots = vec![config.state_root.clone()];
    if home_scan(config.home_identity.as_deref()) {
        roots.push(process_root(config, config.generation));
    }
    for root in &roots {
        validate_directory(root)?;
    }
    Ok(roots)
}

fn process_root(config: &RuntimeConfig, generation: u64) -> PathBuf {
    config
        .state_root
        .join(format!("process-generation-{generation}"))
}

// formal: core — Inspect the observed scope root without following links and preserve absence. | journal_recovery::journal_directory
fn validate_directory(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if journal_directory(metadata.is_dir(), metadata.file_type().is_symlink()) => Ok(()),
        Ok(_) => Err(RuntimeError::rejected(
            "mutation_scope_invalid",
            "mutation generation root is not a real directory",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(RuntimeError::unavailable(
            "mutation_scope_unavailable",
            format!("inspect mutation generation root: {error}"),
        )),
    }
}
