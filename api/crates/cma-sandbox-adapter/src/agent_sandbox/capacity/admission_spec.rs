verus! {

pub open spec fn reserve_allows_attempt_rule(
    class: RuntimeWorkloadClass, available: usize, reserve: usize, result: bool,
) -> bool {
    !result <==> (class is Ordinary && available <= reserve)
}

pub open spec fn immediate_capacity_attempt_rule(
    kind: RuntimeCapacityKind, class: RuntimeWorkloadClass, queued: usize, priority: usize,
    result: bool,
) -> bool {
    !result <==> (kind is Request && class is Ordinary && (queued > 0 || priority > 0))
}

pub open spec fn queued_capacity_attempt_rule(
    head: Option<u64>, ticket: u64, priority: usize, result: bool,
) -> bool {
    result <==> (head is Some && head->Some_0 == ticket && priority == 0)
}

pub open spec fn queue_has_room_rule(depth: usize, limit: usize, result: bool) -> bool {
    !result <==> depth >= limit
}

pub open spec fn open_capacity_ready_rule(
    class: RuntimeWorkloadClass, available: usize, reserve: usize, queued: usize,
    priority: usize, result: bool,
) -> bool {
    result <==> {
        &&& available > 0
        &&& (class is Ordinary ==> available > reserve && queued == 0 && priority == 0)
    }
}

pub open spec fn capacity_deadline_elapsed_rule(observed: Ordering, result: bool) -> bool {
    result <==> (observed is Equal || observed is Greater)
}

pub open spec fn next_capacity_ticket_rule(previous: u64, result: u64) -> bool {
    result as int == (previous as int + 1) % (u64::MAX as int + 1)
}

pub open spec fn capacity_ticket_remains_rule(observed: u64, cancelled: u64, result: bool) -> bool {
    !result <==> observed == cancelled
}

pub open spec fn remaining_capacity_waiters_rule(previous: usize, result: usize) -> bool {
    (previous == 0 && result == 0) || (previous > 0 && result as int + 1 == previous as int)
}

pub open spec fn bounded_capacity_wait_rule(configured: u128, result: u64) -> bool {
    result as int <= configured as int && result <= 250_000_000
        && (result as int == configured as int || result == 250_000_000)
}

pub open spec fn proves_capacity_request_rule(
    kind: RuntimeCapacityKind, same_authority: bool, result: bool,
) -> bool {
    !result <==> (kind is Stream || !same_authority)
}

pub open spec fn request_capacity_kind_rule(kind: RuntimeCapacityKind, result: bool) -> bool {
    !result <==> (kind is Stream)
}

}
