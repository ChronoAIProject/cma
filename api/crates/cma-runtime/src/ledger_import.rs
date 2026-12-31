//! Offline tools never initialize a home, recover a journal or authorize effects.
//! Inventory is evidence, not proof that a legacy writer has stopped.
#[cfg(test)]
mod diagnostics;
pub(crate) mod evidence;
pub(crate) mod inventory;
pub(crate) mod io;
mod isolation;
pub(crate) mod json;
mod plan;
mod plan_io;
mod publication;
mod retirement;
mod retirement_artifact;
pub(crate) mod retirement_move;
mod retirement_stage;
mod sealed;
mod stage;
#[cfg(test)]
mod tests;
mod validation;

use std::time::{Duration, Instant};

use cma_runtime::ledger_import_budget::{ImportLimits, default_import_limits, remaining_import_limits};

use crate::failure::{Result, RuntimeError};

pub(crate) fn cutover_command() -> Result<()> {
    Err(RuntimeError::rejected(
        "mutation_ledger_import_held",
        "live ledger cutover is unavailable until the reviewed maintenance-admission and release-authority protocol in #1461",
    ))
}

pub(crate) async fn inspect_command() -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary = tokio::task::spawn_blocking(move || {
        inventory::scan(&config, Limits::default()).map(|inventory| {
            let mut summary = inventory.summary();
            summary["capacity"] = inventory.capacity_summary(config.generation);
            summary
        })
    })
    .await
    .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
    .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn retirement_preview_command(
    snapshot: std::path::PathBuf,
    digest: String,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary =
        tokio::task::spawn_blocking(move || retirement::preview(&config, &snapshot, &digest))
            .await
            .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
            .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn validate_command() -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary = tokio::task::spawn_blocking(move || {
        let inventory = inventory::scan(&config, Limits::default())?;
        validation::analyze(&config, &inventory).map(|analysis| analysis.summary(&inventory))
    })
    .await
    .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
    .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn retirement_stage_command(
    plan: std::path::PathBuf,
    plan_sha256: String,
    observation: std::path::PathBuf,
    observation_sha256: String,
    destination: std::path::PathBuf,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let runtime = tokio::runtime::Handle::current();
    let summary = tokio::task::spawn_blocking(move || {
        runtime.block_on(retirement_stage::create(
            config,
            retirement_stage::Input {
                plan: &plan,
                plan_sha256: &plan_sha256,
                observation: &observation,
                observation_sha256: &observation_sha256,
            },
            &destination,
        ))
    })
    .await
    .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
    .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn retirement_verify_command(
    path: std::path::PathBuf,
    expected: String,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary =
        tokio::task::spawn_blocking(move || retirement_artifact::verify(&config, &path, &expected))
            .await
            .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
            .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn plan_command(
    destination: std::path::PathBuf,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary = tokio::task::spawn_blocking(move || plan::create(&config, &destination))
        .await
        .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
        .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn verify_plan_command(
    path: std::path::PathBuf,
    expected: String,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let summary = tokio::task::spawn_blocking(move || {
        let (plan, analysis) = sealed::open(&config, &path, &expected)?;
        Ok::<_, RuntimeError>(analysis.summary(&plan.inventory))
    })
    .await
    .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
    .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

pub(crate) async fn stage_command(
    plan: std::path::PathBuf,
    expected: String,
    destination: std::path::PathBuf,
) -> std::result::Result<(), String> {
    let config = crate::config::RuntimeConfig::from_environment()
        .map_err(|_| "runtime ledger inspection configuration is invalid".to_owned())?;
    let runtime = tokio::runtime::Handle::current();
    let summary = tokio::task::spawn_blocking(move || {
        runtime.block_on(stage::create(config, &plan, &expected, &destination))
    })
    .await
    .map_err(|_| "runtime ledger inspection worker failed".to_owned())?
    .map_err(|error| error.to_string())?;
    println!("{summary}");
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) entries: usize,
    pub(crate) bytes: u64,
    pub(crate) metadata_bytes: usize,
    pub(crate) deadline: Duration,
}

impl Default for Limits {
    // formal: core — Use the original entry, byte, metadata and elapsed limits. | ledger_import_budget::default_import_limits
    fn default() -> Self {
        let limits = default_import_limits();
        Self {
            entries: limits.entries,
            bytes: limits.bytes,
            metadata_bytes: limits.metadata_bytes,
            deadline: Duration::new(limits.deadline.0, limits.deadline.1),
        }
    }
}

pub(crate) struct Budget {
    limits: Limits,
    start: Instant,
    pub(crate) entries: usize,
    pub(crate) bytes: u64,
    pub(crate) metadata_bytes: usize,
}

impl Budget {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            limits,
            start: Instant::now(),
            entries: 0,
            bytes: 0,
            metadata_bytes: 0,
        }
    }
    // formal: core — Bind the observed clock duration to the exact configured deadline. | ledger_import_budget::import_within_deadline
    pub(crate) fn check(&self) -> Result<()> {
        if !cma_runtime::ledger_import_budget::import_within_deadline(
            self.start.elapsed().as_nanos(),
            self.limits.deadline.as_nanos(),
        ) {
            return Err(capacity_at_least(
                "elapsed_nanoseconds",
                self.start.elapsed().as_nanos(),
            ));
        }
        Ok(())
    }
    // formal: core — Reuse the exact configured capacities and apply the second clock observation. | ledger_import_budget::remaining_import_limits
    fn remaining_limits(&self) -> Result<Limits> {
        self.check()?;
        let elapsed = self.start.elapsed();
        let limits = ImportLimits {
            entries: self.limits.entries,
            bytes: self.limits.bytes,
            metadata_bytes: self.limits.metadata_bytes,
            deadline: (self.limits.deadline.as_secs(), self.limits.deadline.subsec_nanos()),
        };
        let remaining = remaining_import_limits(limits, (elapsed.as_secs(), elapsed.subsec_nanos()));
        Ok(Limits {
            entries: remaining.entries,
            bytes: remaining.bytes,
            metadata_bytes: remaining.metadata_bytes,
            deadline: Duration::new(remaining.deadline.0, remaining.deadline.1),
        })
    }
    // formal: core — Apply both exact charges and report the first configured refusal. | ledger_import_budget::charge_import_entry
    fn entry(&mut self, name_bytes: usize) -> Result<()> {
        use cma_runtime::ledger_import_budget::{EntryRefusal, charge_import_entry};

        self.check()?;
        let charge = charge_import_entry(
            self.entries,
            self.metadata_bytes,
            name_bytes,
            self.limits.entries,
            self.limits.metadata_bytes,
        );
        self.entries = charge.entries;
        self.metadata_bytes = charge.metadata;
        match charge.refusal {
            None => Ok(()),
            Some(EntryRefusal::Overflow) => Err(capacity()),
            Some(EntryRefusal::Entries) => {
                Err(capacity_at_least("examined_entries", self.entries as u128))
            }
            Some(EntryRefusal::Metadata) => Err(capacity_at_least(
                "metadata_bytes",
                self.metadata_bytes as u128,
            )),
        }
    }

    // formal: core — Charge metadata before sampling the original elapsed-time bound. | ledger_import_budget::charge_import_metadata
    fn path(&mut self, bytes: usize) -> Result<()> {
        use cma_runtime::ledger_import_budget::{Charge, charge_import_metadata};

        match charge_import_metadata(self.metadata_bytes, bytes, self.limits.metadata_bytes) {
            Charge::Overflow => Err(capacity()),
            Charge::Within(total) => {
                self.metadata_bytes = total;
                self.check()
            }
            Charge::Exceeds(total) => {
                self.metadata_bytes = total;
                Err(capacity_at_least("metadata_bytes", total as u128))
            }
        }
    }

    // formal: core — Charge bytes after the deadline check and retain the count on a limit refusal. | ledger_import_budget::charge_import_read
    fn file(&mut self, bytes: u64) -> Result<()> {
        use cma_runtime::ledger_import_budget::{Charge, charge_import_read};

        self.check()?;
        match charge_import_read(self.bytes, bytes, self.limits.bytes) {
            Charge::Overflow => Err(capacity()),
            Charge::Within(total) => {
                self.bytes = total;
                Ok(())
            }
            Charge::Exceeds(total) => {
                self.bytes = total;
                Err(capacity_at_least("requested_read_bytes", total as u128))
            }
        }
    }
}

fn capacity() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_migration_capacity",
        "runtime mutation ledger migration budget is exhausted",
    )
}

fn capacity_at_least(budget: &'static str, lower_bound: u128) -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_migration_capacity",
        format!("runtime mutation ledger migration budget is exhausted; {budget}_at_least={lower_bound}"),
    )
}

#[track_caller]
fn invalid() -> RuntimeError {
    #[cfg(test)]
    diagnostics::record("invalid", None);
    RuntimeError::rejected(
        "mutation_ledger_migration_invalid",
        "runtime mutation ledger migration input requires verification",
    )
}

#[track_caller]
fn invalid_guard(guard: &'static str) -> RuntimeError {
    #[cfg(test)]
    diagnostics::record(guard, None);
    #[cfg(not(test))]
    let _ = guard;
    invalid()
}

#[track_caller]
fn invalid_io(guard: &'static str, error: std::io::Error) -> RuntimeError {
    #[cfg(test)]
    diagnostics::record(guard, Some(error));
    #[cfg(not(test))]
    let _ = (guard, error);
    invalid()
}

fn changed() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_migration_changed",
        "runtime mutation ledger migration input changed during inspection",
    )
}
