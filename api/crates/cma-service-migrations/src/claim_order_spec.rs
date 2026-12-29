pub use claim_order::{check_completion_for_claim, find_manifest, observes_completed_lease, plan_claim, skip_completed_apply, validate_manifest_checksum, ClaimPlan, ClaimStep, CompletionLock};

verus! {

pub open spec fn manifest_lookup_rule(manifests: &[Manifest], id: &str, result: crate::Result<Manifest>) -> bool {
    let slots = manifests@;
    match result {
        Ok(manifest) => exists |i: int| 0 <= i < slots.len()
            && (#[trigger] slots[i]).id@ == id@ && manifest == slots[i]
            && forall |prior: int| 0 <= prior < i ==> (#[trigger] slots[prior]).id@ != id@,
        Err(error) => error@ == "unknown migration"@
            && forall |i: int| 0 <= i < slots.len() ==> (#[trigger] slots[i]).id@ != id@,
    }
}

pub open spec fn manifest_checksum_rule(registered: &str, supplied: &str, result: crate::Result<()>) -> bool {
    (result == Ok(()) <==> registered@ == supplied@)
        && (result == Err("manifest definition drift") <==> registered@ != supplied@)
}

pub open spec fn completed_apply_rule(completed: bool, ready: bool, result: crate::Result<bool>) -> bool {
    &&& (result == Ok(false) <==> !completed)
    &&& (result == Ok(true) <==> completed && ready)
    &&& (result == Err("completed migration postcondition drift") <==> completed && !ready)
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
