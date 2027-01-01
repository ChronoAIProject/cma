verus! {

pub open spec fn launch_home_reservation_rule<E>(
    capacity: FreshHomeCapacity, activation: HomeActivation<E>, reused: bool, plan: LaunchHomeReservation<E>,
) -> bool {
    match plan {
        LaunchHomeReservation::Skip => activation == HomeActivation::Readable(false)
            || (activation == HomeActivation::Readable(true) && capacity is Unlimited),
        LaunchHomeReservation::Refused => activation is Unreadable
            || (activation == HomeActivation::Readable(true) && capacity is Unreadable),
        LaunchHomeReservation::Driver(error) => activation == HomeActivation::Driver(error),
        LaunchHomeReservation::ReusedReceipt { state } => activation == HomeActivation::Readable(true) && capacity is Bounded && reused && state@ == "reused"@,
        LaunchHomeReservation::NewReceipt { limit, reserve, state } => activation == HomeActivation::Readable(true)
            && capacity == FreshHomeCapacity::Bounded { limit, reserve } && !reused && state@ == "reserved"@,
    }
}

pub open spec fn launch_home_read_receipt_rule(terminal: bool, reused: bool, read: bool) -> bool {
    read == (terminal || reused)
}

pub open spec fn launch_home_release_rule<'a>(
    owner: &str, retained_owner: Option<&str>, state: Option<&'a str>, terminal: bool, plan: LaunchHomeRelease<'a>,
) -> bool {
    let owner_matches = retained_owner matches Some(value) && value@ == owner@;
    let live_reused = state matches Some(value) && value@ == "reused"@ && !terminal;
    let closed = state matches Some(value) && (value@ == "consumed"@ || value@ == "released"@);
    let known = state matches Some(value)
        && (value@ == "reserved"@ || value@ == "reused"@ || value@ == "consumed"@ || value@ == "released"@);
    match plan {
        LaunchHomeRelease::Skip => owner_matches && (live_reused || closed),
        LaunchHomeRelease::Refused => !owner_matches || !known,
        LaunchHomeRelease::Update { state: original, next, decrement_pending } => owner_matches
            && state == Some(original) && (original@ == "reserved"@ || (original@ == "reused"@ && terminal))
            && (decrement_pending <==> original@ == "reserved"@)
            && next@ == if terminal { "released"@ } else { "reused"@ },
    }
}

pub open spec fn pending_home_field_rule(field: PendingHomeField, decoded: Result<u64, PendingHomeError>) -> bool {
    match field {
        PendingHomeField::Missing => decoded == Ok(0),
        PendingHomeField::Integer(count) if count >= 0 => decoded == Ok(count as u64),
        PendingHomeField::Integer(_) => decoded == Err(PendingHomeError::Negative),
        PendingHomeField::InvalidType => decoded == Err(PendingHomeError::InvalidType),
    }
}

pub open spec fn launch_home_can_decrement_rule(pending: u64, decrement: bool) -> bool {
    decrement == (pending > 0)
}

}
