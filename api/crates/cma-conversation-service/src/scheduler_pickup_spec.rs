verus! {

pub open spec fn control_capacity_rule(
    active: usize, concurrency: usize, active_interrupts: Option<usize>, allowed: bool,
) -> bool {
    allowed <==> active < concurrency
        || (active_interrupts matches Some(count) && 2 * (count as int + 1) <= concurrency as int)
}

pub open spec fn control_poll_rule(
    has_capacity: bool, queued_interrupt: bool, pending_read: bool, allowed: bool,
) -> bool {
    allowed <==> (has_capacity && !(queued_interrupt || pending_read))
}

pub open spec fn pickup_owner_scope_rule<T>(
    observed: &Option<Result<Vec<T>, ()>>,
    result: &PickupOwnerScope<T>,
) -> bool {
    match result {
        PickupOwnerScope::Unscoped => observed is None,
        PickupOwnerScope::Current(ids) => observed matches Some(Ok(original)) && original@.len() > 0 && ids@ == original@,
        PickupOwnerScope::Unavailable => (observed matches Some(Err(())))
            || (observed matches Some(Ok(original)) && original@.len() == 0),
    }
}

pub open spec fn queue_id_available_rule(queued: bool, active: bool, allowed: bool) -> bool {
    allowed <==> !queued && !active
}

pub open spec fn queue_backoff_pending_rule(remaining_ns: Option<u128>, wait: bool) -> bool {
    wait <==> match remaining_ns {
        Some(nanos) => nanos as int > 0,
        None => false,
    }
}

pub open spec fn queue_reconcile_lookup_rule(
    dispatched: bool, reconcile_current: bool, streaming_progress: bool, lookup: bool,
) -> bool {
    lookup <==> (dispatched && reconcile_current) || (dispatched && streaming_progress)
}

pub open spec fn pickup_authority_is_current<T>() -> spec_fn(Option<T>) -> bool {
    |row: Option<T>| row is Some
}

pub open spec fn pickup_authority_text<T>() -> spec_fn(Option<T>) -> T {
    |row: Option<T>| row->Some_0
}

pub open spec fn pickup_authority_ids<T>(rows: Seq<Option<T>>) -> Seq<T> {
    rows.filter(pickup_authority_is_current()).map_values(pickup_authority_text())
}

pub open spec fn pickup_current_authorities_rule<T>(
    observed: &Option<Result<Vec<Option<T>>, ()>>,
    scope: &PickupOwnerScope<T>,
) -> bool {
    match observed {
        None => scope is Unscoped,
        Some(Err(())) => scope is Unavailable,
        Some(Ok(rows)) => {
            let expected = pickup_authority_ids(rows@);
            match scope {
                PickupOwnerScope::Current(actual) => expected.len() > 0 && actual@ == expected,
                PickupOwnerScope::Unavailable => expected.len() == 0,
                PickupOwnerScope::Unscoped => false,
            }
        }
    }
}

}
