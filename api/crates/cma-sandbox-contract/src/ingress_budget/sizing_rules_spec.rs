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

pub open spec fn allocation_size_prefix(allocations: Seq<usize>, end: nat) -> nat
    decreases end
{
    if end == 0 || end > allocations.len() {
        0
    } else {
        allocation_size_prefix(allocations, (end - 1) as nat)
            + allocations[(end - 1) as int] as nat
    }
}

pub proof fn allocation_prefix_monotonic(allocations: Seq<usize>, lower: nat, upper: nat)
    requires lower <= upper <= allocations.len(),
    ensures allocation_size_prefix(allocations, lower) <= allocation_size_prefix(allocations, upper),
    decreases upper - lower
{
    if lower < upper {
        allocation_prefix_monotonic(allocations, lower, (upper - 1) as nat);
    }
}

pub open spec fn ingress_allocation_total_rule(allocations: Seq<usize>, result: Option<usize>) -> bool {
    let total = allocation_size_prefix(allocations, allocations.len());
    if total <= u32::MAX as usize && total <= usize::MAX {
        result matches Some(bytes) && bytes as nat == total
    } else {
        result is None
    }
}

}
