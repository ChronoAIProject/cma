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

// Rule — Charge the original working bytes, future layout, and scope owner in the original phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_operation_storage_rule(phase, working, future, scope, result)))]
pub fn source_operation_storage(
    phase: &'static str,
    working: usize,
    future: usize,
    scope: usize,
) -> Result<usize, &'static str> {
    let subtotal = component_owner_capacity(working, future).ok_or(phase)?;
    component_owner_capacity(subtotal, scope).ok_or(phase)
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

// Rule — Charge exactly the array's element count times its retained element size.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures array_capacity_rule(count, element_size, bytes)))]
pub fn array_capacity(count: usize, element_size: usize) -> Option<usize> {
    count.checked_mul(element_size)
}

// Rule — Match all four byte counts and the exact optional attachment limit.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures class_bounds_match_rule(
    installed, requested, installed_limit, requested_limit, equal,
)))]
pub fn same_class_bounds(
    installed: (usize, usize, usize, usize),
    requested: (usize, usize, usize, usize),
    installed_limit: Option<usize>,
    requested_limit: Option<usize>,
) -> bool {
    installed.0 == requested.0
        && installed.1 == requested.1
        && installed.2 == requested.2
        && installed.3 == requested.3
        && match (installed_limit, requested_limit) {
            (Some(installed), Some(requested)) => installed == requested,
            (None, None) => true,
            _ => false,
        }
}

// Rule — Refuse an unsupported platform first, then charge the complete representable class pool layout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures semaphore_storage_capacity_rule(
    supported, semaphore, owners, alignment, lock, result,
)))]
pub fn semaphore_storage_capacity(
    supported: bool,
    semaphore: usize,
    owners: usize,
    alignment: usize,
    lock: usize,
) -> Result<usize, &'static str> {
    if !supported {
        return Err("unsupported class pool layout");
    }
    let layouts = [semaphore, owners, alignment, lock];
    let total = allocation_total(&layouts);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(allocation_size_suffix, 5);
        assert(allocation_size_suffix(layouts@, 0)
            == semaphore as nat + owners as nat + alignment as nat + lock as nat);
    }
    total.ok_or("semaphore storage")
}

// Rule — Charge every bounded channel block, its padding and the shared channel once.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures channel_capacity_rule(
    capacity, senders, word_bits, element_size, header, alignment, channel, bytes,
)))]
pub fn channel_capacity(
    capacity: usize,
    senders: usize,
    word_bits: u32,
    element_size: usize,
    header: usize,
    alignment: usize,
    channel: usize,
) -> Option<usize> {
    let slots = if word_bits == 64 { 32 } else { 16 };
    let partial = if capacity % slots == 0 { 0 } else { 1 };
    let queued_blocks = capacity / slots + partial;
    let blocks = queued_blocks.checked_add(2)?.checked_add(senders)?;
    let block = slots.checked_mul(element_size)?.checked_add(header)?.checked_add(alignment)?;
    blocks.checked_mul(block)?.checked_add(channel)
}

// Rule — Refuse unsupported extension layout before computing any charge and preserve the requested phase on overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_extension_storage_rule(
    supported, phase, payload, node, lock, result,
)))]
pub fn scope_extension_storage(
    supported: bool,
    phase: &'static str,
    payload: usize,
    node: usize,
    lock: usize,
) -> Result<usize, &'static str> {
    if !supported {
        return Err("unsupported scope extension platform layout");
    }
    let layouts = [payload, node, lock];
    let total = allocation_total(&layouts);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(allocation_size_suffix, 4);
        assert(allocation_size_suffix(layouts@, 0)
            == payload as nat + node as nat + lock as nat);
    }
    total.ok_or(phase)
}

// Rule — Remove exactly the two resident charges from the original metadata allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(bytes =>
    requires root as int + classes as int <= metadata as int,
    ensures process_storage_capacity_rule(metadata, root, classes, bytes),
))]
pub fn process_storage_capacity(metadata: usize, root: usize, classes: usize) -> usize {
    metadata - root - classes
}

// Rule — Charge the same semaphore layout once for each of the three resident classes.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures class_pool_capacity_rule(semaphore, total)))]
pub fn class_pool_capacity(semaphore: usize) -> Option<usize> {
    let total = semaphore.checked_mul(3)?;
    if total <= u32::MAX as usize {
        Some(total)
    } else {
        None
    }
}

// Rule — Charge both Arc layouts within the original representable byte ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures component_owner_capacity_rule(payload, reservation, total)))]
pub fn component_owner_capacity(payload: usize, reservation: usize) -> Option<usize> {
    let total = payload.checked_add(reservation)?;
    if total <= u32::MAX as usize {
        Some(total)
    } else {
        None
    }
}

// Rule — Charge the complete payload and reservation Arc layouts together.
#[cfg_attr(verus_keep_ghost, verus_spec(total =>
    requires payload as int + reservation as int <= usize::MAX as int,
    ensures shared_owner_capacity_rule(payload, reservation, total),
))]
pub fn shared_owner_capacity(payload: usize, reservation: usize) -> usize {
    payload + reservation
}

// Rule — Refuse an empty attachment limit and retain the exact positive limit.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures attachment_limit_rule(requested, limit)))]
pub fn attachment_limit(requested: usize) -> Option<usize> {
    if requested == 0 {
        None
    } else {
        Some(requested)
    }
}

// Rule — Keep exactly the resident metadata that remains after the returnable class charge.
#[cfg_attr(verus_keep_ghost, verus_spec(bootstrap =>
    requires classes <= metadata,
    ensures resident_bootstrap_capacity_rule(metadata, classes, bootstrap),
))]
pub fn resident_bootstrap_capacity(metadata: usize, classes: usize) -> usize {
    metadata - classes
}
