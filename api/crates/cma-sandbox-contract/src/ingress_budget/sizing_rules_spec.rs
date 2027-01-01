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

}
