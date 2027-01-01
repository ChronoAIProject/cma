verus! {

pub open spec fn initial_ingress_floors_rule(total: usize, control: usize, transformation: usize, metadata: usize, result: bool) -> bool {
    result <==> (
        control > 0 && transformation > 0
        && (control as int + transformation as int + metadata as int) < total as int
        && total as int <= u32::MAX as int
    )
}

pub open spec fn ingress_process_floor_rule(total: usize, control: usize, transformation: usize, metadata: usize, additional: usize, result: Option<usize>) -> bool {
    let retained = metadata as int + additional as int;
    if (retained + control as int + transformation as int) < total as int {
        result matches Some(bytes) && bytes as int == retained
    } else {
        result is None
    }
}

pub open spec fn allocation_size_suffix(allocations: Seq<usize>, start: nat) -> nat
    decreases allocations.len() - start
{
    if start >= allocations.len() {
        0
    } else {
        allocations[start as int] as nat
            + allocation_size_suffix(allocations, (start + 1) as nat)
    }
}

pub open spec fn ingress_allocation_total_rule(allocations: Seq<usize>, result: Option<usize>) -> bool {
    let total = allocation_size_suffix(allocations, 0);
    if total <= u32::MAX as usize && total <= usize::MAX {
        result matches Some(bytes) && bytes as nat == total
    } else {
        result is None
    }
}


pub open spec fn available_capacity_rule(root: usize, class: Option<usize>, available: usize) -> bool {
    match class {
        Some(class) if class < root => available == class,
        _ => available == root,
    }
}

pub open spec fn data_capacity_rule(
    total: usize,
    control: usize,
    transformation: usize,
    metadata: usize,
    available: usize,
) -> bool {
    available as int + control as int + transformation as int + metadata as int == total as int
}


pub open spec fn permit_count_rule(bytes: usize, count: Option<u32>) -> bool {
    if bytes as int <= u32::MAX as int {
        count matches Some(value) && value as int == bytes as int
    } else {
        count is None
    }
}

pub open spec fn split_fits_rule(held: usize, requested: usize, fits: bool) -> bool {
    fits <==> requested <= held
}


pub open spec fn array_capacity_rule(count: usize, element_size: usize, bytes: Option<usize>) -> bool {
    let total = count as int * element_size as int;
    if total <= usize::MAX as int {
        bytes matches Some(size) && size as int == total
    } else {
        bytes is None
    }
}

pub open spec fn class_bounds_match_rule(
    installed: (usize, usize, usize, usize),
    requested: (usize, usize, usize, usize),
    installed_limit: Option<usize>,
    requested_limit: Option<usize>,
    equal: bool,
) -> bool {
    equal <==> installed == requested && installed_limit == requested_limit
}

pub open spec fn semaphore_storage_capacity_rule(
    supported: bool, semaphore: usize, owners: usize, alignment: usize, lock: usize,
    result: Result<usize, &'static str>,
) -> bool {
    let total = semaphore as int + owners as int + alignment as int + lock as int;
    if !supported {
        result matches Err(phase) && phase@ == "unsupported class pool layout"@
    } else if total <= u32::MAX as int && total <= usize::MAX as int {
        result matches Ok(bytes) && bytes as int == total
    } else {
        result matches Err(phase) && phase@ == "semaphore storage"@
    }
}

pub open spec fn channel_capacity_rule(
    capacity: usize, senders: usize, word_bits: u32, element_size: usize,
    header: usize, alignment: usize, channel: usize, bytes: Option<usize>,
) -> bool {
    let slots = if word_bits == 64 { 32int } else { 16int };
    let partial = if capacity as int % slots == 0 { 0int } else { 1int };
    let queued = capacity as int / slots + partial;
    let blocks = queued + 2 + senders as int;
    let block = slots * element_size as int + header as int + alignment as int;
    let total = blocks * block + channel as int;
    if blocks <= usize::MAX as int && block <= usize::MAX as int && total <= usize::MAX as int {
        bytes matches Some(size) && size as int == total
    } else {
        bytes is None
    }
}


pub open spec fn scope_extension_storage_rule(
    supported: bool, phase: &'static str, payload: usize, node: usize, lock: usize,
    result: Result<usize, &'static str>,
) -> bool {
    let total = payload as int + node as int + lock as int;
    if !supported {
        result matches Err(reason) && reason@ == "unsupported scope extension platform layout"@
    } else if total <= u32::MAX as int && total <= usize::MAX as int {
        result matches Ok(bytes) && bytes as int == total
    } else {
        result matches Err(reason) && reason@ == phase@
    }
}


pub open spec fn process_storage_capacity_rule(
    metadata: usize, root: usize, classes: usize, bytes: usize,
) -> bool {
    bytes as int == metadata as int - root as int - classes as int
}

pub open spec fn class_pool_capacity_rule(semaphore: usize, result: Option<usize>) -> bool {
    let bytes = 3 * semaphore as int;
    if bytes <= u32::MAX as int && bytes <= usize::MAX as int {
        result matches Some(total) && total as int == bytes
    } else {
        result is None
    }
}

pub open spec fn component_owner_capacity_rule(
    payload: usize, reservation: usize, result: Option<usize>,
) -> bool {
    let bytes = payload as int + reservation as int;
    if bytes <= u32::MAX as int && bytes <= usize::MAX as int {
        result matches Some(total) && total as int == bytes
    } else {
        result is None
    }
}


pub open spec fn shared_owner_capacity_rule(payload: usize, reservation: usize, total: usize) -> bool {
    total as int == payload as int + reservation as int
}


pub open spec fn attachment_limit_rule(requested: usize, limit: Option<usize>) -> bool {
    if requested == 0 {
        limit is None
    } else {
        limit matches Some(retained) && retained == requested
    }
}

pub open spec fn resident_bootstrap_capacity_rule(metadata: usize, classes: usize, bootstrap: usize) -> bool {
    bootstrap as int == metadata as int - classes as int
}

pub open spec fn source_operation_storage_rule(
    phase: &'static str, working: usize, future: usize, scope: usize,
    result: Result<usize, &'static str>,
) -> bool {
    let total = working as nat + future as nat + scope as nat;
    if total <= u32::MAX as usize && total <= usize::MAX {
        result matches Ok(bytes) && bytes as nat == total
    } else {
        result == Err(phase)
    }
}

}
