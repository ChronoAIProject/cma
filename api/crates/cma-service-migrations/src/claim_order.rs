#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::manifest_lookup_rule(manifests, id, result)))]
pub fn find_manifest(manifests: &[crate::Manifest], id: &str) -> crate::Result<crate::Manifest> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= manifests.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] manifests@[i]).id@ != id@,
        decreases manifests.len() - index
    ))]
    while index < manifests.len() {
        let manifest = manifests[index];
        if manifest.id == id {
            return Ok(manifest);
        }
        index += 1;
    }
    Err("unknown migration")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::manifest_checksum_rule(registered, supplied, result)))]
pub fn validate_manifest_checksum(registered: &str, supplied: &str) -> crate::Result<()> {
    if registered == supplied {
        Ok(())
    } else {
        Err("manifest definition drift")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::completed_apply_rule(completed, ready, result)))]
pub fn skip_completed_apply(completed: bool, ready: bool) -> crate::Result<bool> {
    if completed && !ready {
        return Err("completed migration postcondition drift");
    }
    Ok(completed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimStep {
    CheckHistory,
    CheckCompletion(bool),
    AcquireLease(bool),
    InterruptOlderAttempts,
    InsertAttempt { legacy: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimPlan<'a> {
    pub prerequisites: &'a [&'a str],
    pub steps: Vec<ClaimStep>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::claim_plan_rule(prerequisites, legacy, followup, &result)))]
pub fn plan_claim<'a>(prerequisites: &'a [&'a str], legacy: bool, followup: bool) -> ClaimPlan<'a> {
    let mut steps = Vec::new();
    steps.push(ClaimStep::CheckHistory);
    if !legacy {
        steps.push(ClaimStep::CheckCompletion(followup));
    }
    steps.push(ClaimStep::AcquireLease(!legacy));
    steps.push(ClaimStep::InterruptOlderAttempts);
    steps.push(ClaimStep::InsertAttempt { legacy });
    ClaimPlan {
        prerequisites: if legacy { &[] } else { prerequisites },
        steps,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::claim_order_rule(completed, followup, result)))]
pub fn check_completion_for_claim(completed: bool, followup: bool) -> crate::Result<()> {
    match (completed, followup) {
        (true, false) => Err("migration already completed; rerun status"),
        (false, true) => Err("migration completion is required before follow-up preparation"),
        _ => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionLock {
    Idle {
        holder_empty: bool,
        no_pending_effect: bool,
    },
    Active {
        different_manifest: bool,
        checksum_matches: bool,
        has_holder: bool,
    },
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::completion_observer_rule(current, completed, &lock, result)))]
pub fn observes_completed_lease(
    current: Option<i64>,
    completed: i64,
    lock: CompletionLock,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    if current < completed {
        return false;
    }
    match lock {
        CompletionLock::Idle {
            holder_empty,
            no_pending_effect,
        } => holder_empty && no_pending_effect,
        CompletionLock::Active {
            different_manifest,
            checksum_matches,
            has_holder,
        } => current > completed && different_manifest && checksum_matches && has_holder,
        CompletionLock::Invalid => false,
    }
}
