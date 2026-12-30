pub use claim_order::{check_claim_observation, claim_readback, idle_observation, observes_prepared_followup, ClaimObservation, check_completion_for_claim, observes_completed_lease, plan_claim, validate_manifest_checksum, ClaimPlan, ClaimStep, CompletionLock};

verus! {

pub open spec fn manifest_checksum_rule(registered: &str, supplied: &str, result: crate::Result<()>) -> bool {
    (result == Ok(()) <==> registered@ == supplied@)
        && (result == Err("manifest definition drift") <==> registered@ != supplied@)
}

pub open spec fn claim_plan_rule(prerequisites: &[&str], legacy: bool, followup: bool, result: &ClaimPlan) -> bool {
    let common_writes = seq![ClaimStep::AcquireLease(!legacy), ClaimStep::InterruptOlderAttempts, ClaimStep::InsertAttempt { legacy }];
    let admission = if legacy { seq![ClaimStep::CheckHistory] } else { seq![ClaimStep::CheckHistory, ClaimStep::CheckCompletion(followup)] };
    &&& result.prerequisites@ =~= if legacy { Seq::<&str>::empty() } else { prerequisites@ }
    &&& result.steps@ =~= admission + common_writes
}

pub open spec fn claim_order_rule(completed: bool, followup: bool, result: crate::Result<()>) -> bool {
    if completed == followup {
        result == Ok(())
    } else if followup {
        result == Err("migration completion is required before follow-up preparation")
    } else {
        result == Err("migration already completed; rerun status")
    }
}

}

verus! {

pub open spec fn completion_observer_rule(
    current: Option<i64>,
    completed: i64,
    lock: &CompletionLock,
    result: bool,
) -> bool {
    let idle = match lock {
        CompletionLock::Idle { holder_empty, no_pending_effect } => *holder_empty && *no_pending_effect,
        _ => false,
    };
    let advanced = match lock {
        CompletionLock::Active { different_manifest, checksum_matches, has_holder } =>
            *different_manifest && *checksum_matches && *has_holder,
        _ => false,
    };
    result == (current.is_some()
        && ((current->Some_0 >= completed && idle) || (current->Some_0 > completed && advanced)))
}

pub open spec fn claim_observation_rule(observation: ClaimObservation, result: crate::Result<()>) -> bool {
    match observation {
        ClaimObservation::PrerequisiteCompleted(completed) =>
            result == if completed { Ok(()) } else { Err("migration prerequisite is incomplete") },
        ClaimObservation::UnknownHistoryPresent(unknown) =>
            result == if unknown { Err("unknown migration history or checksum; older migrator refused") } else { Ok(()) },
    }
}

pub open spec fn claim_readback_rule<T>(fence: Option<i64>, started: Option<T>, result: crate::Result<(i64, T)>) -> bool {
    match (fence, started) {
        (None, _) => result == Err("invalid migration fence"),
        (Some(_), None) => result == Err("invalid migration clock"),
        (Some(fence), Some(started)) => result == Ok((fence, started)),
    }
}

pub open spec fn prepared_followup_rule(ready: bool, active_is_null: bool, pending: Option<bool>, result: bool) -> bool {
    result <==> ready && active_is_null && pending == Some(false)
}

pub open spec fn idle_observation_rule(qualified: bool, pending: Option<bool>, result: bool) -> bool {
    result <==> qualified && pending == Some(false)
}

}
