verus! {

pub open spec fn child_capacity_read_rule(count: u64, result: ChildCapacityRead) -> bool {
    if count > 16 { result == ChildCapacityRead::Count(count) } else { result is LegacyReservation }
}

pub open spec fn child_capacity_retained_rule(count: u64, reservation: bool, result: Result<u64, ()>) -> bool {
    if reservation { result == Err(()) } else { result == Ok(count) }
}

}
