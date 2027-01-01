//! Checked sizing used by the original admission call sites.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sizing_rules_spec.rs");

// Rule — Require two positive floors and room for data under the representable root capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_ingress_floors_rule(total, control, transformation, metadata, result)))]
pub fn initial_floors_fit(total: usize, control: usize, transformation: usize, metadata: usize) -> bool {
    let Some(floors) = control.checked_add(transformation) else {
        return false;
    };
    let Some(floors) = floors.checked_add(metadata) else {
        return false;
    };
    control > 0 && transformation > 0 && floors < total && total <= u32::MAX as usize
}

// Rule — Keep every original floor and increase metadata only when data has remaining capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_process_floor_rule(total, control, transformation, metadata, additional, result)))]
pub fn with_process_floor(total: usize, control: usize, transformation: usize, metadata: usize, additional: usize) -> Option<usize> {
    let metadata = metadata.checked_add(additional)?;
    let reserved = metadata.checked_add(control)?.checked_add(transformation)?;
    if reserved < total {
        Some(metadata)
    } else {
        None
    }
}
