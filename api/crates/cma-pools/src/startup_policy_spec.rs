verus! {

pub open spec fn initial_sync_label_rule(outcome: InitialSync, label: &str) -> bool {
    match outcome {
        InitialSync::Synced => label@ == "synced"@,
        InitialSync::Deferred => label@ == "deferred"@,
    }
}

pub open spec fn initial_sync_outcome_rule(observed: Option<bool>, result: InitialSync) -> bool {
    (result is Synced) <==> observed == Some(true)
}

pub open spec fn lane_seed_outcome_rule<E>(
    seeded: Option<Result<(), E>>, result: LaneSeedOutcome<E>,
) -> bool {
    match seeded {
        None => result is TimedOut,
        Some(Ok(())) => result is Complete,
        Some(Err(error)) => result matches LaneSeedOutcome::Unavailable(value) && value == error,
    }
}

}
