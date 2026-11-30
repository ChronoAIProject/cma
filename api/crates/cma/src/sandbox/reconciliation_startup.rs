//! Binding recovery runs under lifecycle worker supervision.

#[cfg(test)]
#[path = "reconciliation_startup_batch.rs"]
mod batch;
#[path = "reconciliation_startup_binding.rs"]
mod binding;
#[cfg(test)]
#[path = "reconciliation_startup_targets.rs"]
mod targets;
