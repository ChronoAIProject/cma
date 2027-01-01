//! Validate the retained latest and legacy previous checkpoint in storage order.

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_history_spec.rs");

/// Check actual retained records before requiring strictly increasing epochs.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires checkpoint_history_defined(latest, previous, validate, epoch),
    ensures checkpoint_history_rule(latest, previous, validate, epoch, result),
))]
pub fn validate_checkpoint_history<'a, Record>(
    latest: Option<&'a Record>,
    previous: Option<&'a Record>,
    validate: impl Fn(&'a Record) -> Result<(), SandboxModelError>,
    epoch: impl Fn(&'a Record) -> u64,
) -> Result<(), SandboxModelError> {
    let Some(latest) = latest else {
        if previous.is_some() {
            return Err(SandboxModelError::InvalidValue {
                field: "sandbox.checkpoint",
            });
        }
        return Ok(());
    };

    validate(latest)?;
    if let Some(previous) = previous {
        validate(previous)?;
        if epoch(previous) >= epoch(latest) {
            return Err(SandboxModelError::InvalidValue {
                field: "sandbox.checkpoint",
            });
        }
    }
    Ok(())
}
/// Classify an already-validated replacement against the actual latest checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires checkpoint_publication_observations_defined(latest, incoming, equal, epoch),
    ensures checkpoint_publication_permission_rule(latest, incoming, equal, epoch, result),
))]
pub fn checkpoint_publication_replays<'a, Record>(
    latest: Option<&'a Record>,
    incoming: &'a Record,
    equal: impl FnOnce(&'a Record, &'a Record) -> bool,
    epoch: impl Fn(&'a Record) -> u64,
) -> Result<bool, SandboxModelError> {
    let Some(latest) = latest else {
        return Ok(false);
    };
    if equal(latest, incoming) {
        return Ok(true);
    }
    if epoch(incoming) <= epoch(latest) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.checkpoint",
        });
    }
    Ok(false)
}

/// Return the original previous checkpoint before the original latest checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(evicted =>
    ensures checkpoint_evictions_rule(previous, latest, evicted@),
))]
pub fn checkpoint_evictions<Record>(
    previous: Option<Record>,
    latest: Option<Record>,
) -> Vec<Record> {
    let mut evicted = Vec::new();
    if let Some(previous) = previous {
        evicted.push(previous);
    }
    if let Some(latest) = latest {
        evicted.push(latest);
    }
    evicted
}
