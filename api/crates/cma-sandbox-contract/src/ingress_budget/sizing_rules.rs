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

// Rule — Charge each allocation in order and keep the exact representable total.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_allocation_total_rule(allocations@, result)))]
pub fn allocation_total(allocations: &[usize]) -> Option<usize> {
    let mut total = 0usize;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= allocations.len(),
            total as nat + allocation_size_suffix(allocations@, index as nat)
                == allocation_size_suffix(allocations@, 0),
        decreases allocations.len() - index
    ))]
    while index < allocations.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(allocation_size_suffix(allocations@, index as nat)
                == allocations@[index as int] as nat
                    + allocation_size_suffix(allocations@, (index + 1) as nat));
        }
        let Some(next) = total.checked_add(allocations[index]) else {
            return None;
        };
        total = next;
        index += 1;
    }
    if total <= u32::MAX as usize {
        Some(total)
    } else {
        None
    }
}

// Rule — Use the lower of the observed root and class capacities, or the root if no class is present.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures available_capacity_rule(root, class, available)))]
pub fn available_capacity(root: usize, class: Option<usize>) -> usize {
    root.min(class.unwrap_or(usize::MAX))
}

// Rule — Subtract each original admitted floor from the root capacity in order.
#[cfg_attr(verus_keep_ghost, verus_spec(available =>
    requires control as int + transformation as int + metadata as int <= total as int,
    ensures data_capacity_rule(total, control, transformation, metadata, available),
))]
pub fn data_capacity(total: usize, control: usize, transformation: usize, metadata: usize) -> usize {
    total - control - transformation - metadata
}

// Rule — Convert an exact permit count only when the semaphore's u32 parameter can represent it.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures permit_count_rule(bytes, count)))]
pub fn permit_count(bytes: usize) -> Option<u32> {
    if bytes <= u32::MAX as usize {
        Some(bytes as u32)
    } else {
        None
    }
}

// Rule — The requested split may use every held permit and may never exceed the held count.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures split_fits_rule(held, requested, fits)))]
pub fn split_fits(held: usize, requested: usize) -> bool {
    requested <= held
}
