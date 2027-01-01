//! Validate retained rotation accounting and select one exact count successor.

use cma_types::seconds_from_rfc3339;

use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("accounting_spec.rs");

/// A nonzero count and its parseable UTC boundary must be retained together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_rotation_accounting_rule(rotations, previous, result)))]
pub fn check_rotation_accounting(
    rotations: u32,
    previous: Option<&str>,
) -> Result<(), SandboxModelError> {
    if (rotations == 0) != previous.is_none() {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.rotation.accounting",
        });
    }
    if let Some(stamp) = previous {
        if seconds_from_rfc3339(stamp).is_none() {
            return Err(SandboxModelError::InvalidValue {
                field: "sandbox.rotation.accounting",
            });
        }
    }
    Ok(())
}

/// Replays keep the count even at its maximum. New boundaries advance it once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_rotation_count_rule(rotations, previous, boundary, result)))]
pub fn next_rotation_count(
    rotations: u32,
    previous: Option<&str>,
    boundary: &str,
) -> Result<Option<u32>, SandboxModelError> {
    check_rotation_accounting(rotations, previous)?;
    let Some(current_second) = seconds_from_rfc3339(boundary) else {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.rotation.accounting",
        });
    };
    if let Some(stamp) = previous {
        if stamp == boundary {
            return Ok(None);
        }
        if let Some(previous_second) = seconds_from_rfc3339(stamp) {
            if previous_second > current_second {
                return Err(SandboxModelError::InvalidValue {
                    field: "sandbox.rotation.accounting",
                });
            }
        }
    }
    let Some(next) = rotations.checked_add(1) else {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.rotation.accounting",
        });
    };
    Ok(Some(next))
}
