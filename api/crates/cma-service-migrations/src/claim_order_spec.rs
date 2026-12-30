pub use claim_order::{check_completion_for_claim, observes_completed_lease, plan_claim, validate_manifest_checksum, ClaimPlan, ClaimStep, CompletionLock};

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

}
