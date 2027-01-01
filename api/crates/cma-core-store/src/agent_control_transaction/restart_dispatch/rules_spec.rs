// The exact choices of a Restart that records the Open of its Agent.

verus! {

pub open spec fn restart_dispatch_running(lease: &LeaseObservation<'_>, times: DispatchTimes) -> bool {
    match (times.updated, times.dispatched) {
        (Some(updated), Some(dispatched)) => {
            &&& lease.phase is Executing
            &&& updated <= dispatched
            &&& dispatched as int * 1_000 < lease.until_ms as int
            &&& dispatched as int * 1_000 < lease.deadline_ms as int
        },
        _ => false,
    }
}

pub open spec fn restart_dispatch_parents<L, C>(parents: &DispatchParents<'_, L, C>) -> bool {
    &&& parents.sandbox is Active
    &&& parents.operation is None
    &&& parents.capture is None
    &&& parents.delivered
    &&& parents.workspace is Ready
    &&& parents.worktree_revision == parents.source_revision
}

#[verifier::prophetic]
pub open spec fn restart_dispatch_permit_rule<L, C, F: FnOnce() -> bool, G: FnOnce() -> bool, H: FnOnce() -> bool, I: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>,
    times: DispatchTimes,
    parents: &DispatchParents<'_, L, C>,
    request: F,
    options: G,
    retained: H,
    qualified: I,
    permitted: bool,
) -> bool {
    if !(restart_dispatch_running(lease, times) && restart_dispatch_parents(parents)) {
        !permitted
    } else if permitted {
        &&& request.ensures((), true)
        &&& options.ensures((), true)
        &&& retained.ensures((), true)
        &&& qualified.ensures((), true)
    } else {
        ||| request.ensures((), false)
        ||| options.ensures((), false)
        ||| retained.ensures((), false)
        ||| qualified.ensures((), false)
    }
}

#[verifier::prophetic]
pub open spec fn restart_dispatch_step_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: Option<&'a T>,
    requested: &'a T,
    equal: F,
    step: DispatchStep,
) -> bool {
    match recorded {
        None => step is Write,
        Some(recorded) => match step {
            DispatchStep::Write => false,
            DispatchStep::Repeat => equal.ensures((recorded, requested), true),
            DispatchStep::Refuse => equal.ensures((recorded, requested), false),
        },
    }
}

pub open spec fn restart_dispatch_end_rule<E>(written: bool, resolution: CommitResolution<E>, end: DispatchEnd<E>) -> bool {
    match resolution {
        CommitResolution::Committed => end is Recorded,
        CommitResolution::Retry(_) => end is Again,
        CommitResolution::Unknown(error) => if written { end == DispatchEnd::ReadBack(error) } else { end is Again },
        CommitResolution::Failed(error) => end == DispatchEnd::<E>::Failed(error),
    }
}

pub open spec fn restart_dispatch_publication_rule(found: Option<bool>, proved: bool) -> bool {
    proved <==> found != Some(false)
}

pub open spec fn keeps_receipt(kept: Seq<usize>, row: int) -> bool {
    exists |place: int| 0 <= place < kept.len() && #[trigger] kept[place] as int == row
}

pub open spec fn restart_process_effect_rule(effect: CapacityEffect, process: bool) -> bool {
    process == (effect is OpenConversation || effect is CloseProcess)
}

pub open spec fn restart_kept_receipts_rule(effects: Seq<CapacityEffect>, end: int, kept: Seq<usize>) -> bool {
    &&& forall |place: int| 0 <= place < kept.len()
        ==> (#[trigger] kept[place] as int) < end && restart_process_effect_rule(effects[kept[place] as int], false)
    &&& forall |left: int, right: int| 0 <= left < right < kept.len() ==> #[trigger] kept[left] < #[trigger] kept[right]
    &&& forall |row: int| 0 <= row < end && restart_process_effect_rule(#[trigger] effects[row], false) ==> keeps_receipt(kept, row)
}

pub open spec fn restart_dispatch_guard_rule(agent: &str, first: Option<(i64, i64)>, guard: &DispatchGuard<'_>) -> bool {
    &&& guard.agent@ == agent@
    &&& guard.status@ == "restarting"@
    &&& guard.position == first
    &&& match first {
        None => guard.absent is None,
        Some(_) => {
            &&& guard.absent matches Some(fields)
            &&& fields@[0]@ == "channel_reuse_cleanup_execution"@
            &&& fields@[1]@ == "channel_history_seal"@
            &&& fields@[2]@ == "control_restart_dispatch_v1"@
        },
    }
}

}
