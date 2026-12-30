verus! {

use cma_sandbox_domain::lease::lease_facts;

/// All retained evidence, independent of the effect's current numbered lease.
pub open spec fn evidence<T, A, W, D>(effect: &WorkspaceEffect<T, A, W, D>)
    -> (Option<(String, u64)>, Option<T>, Seq<A>, Seq<W>, Option<D>)
{
    (effect.discarded_initialization, effect.target, effect.agents@, effect.worktrees@,
        effect.directory_removal)
}

pub open spec fn initial_effect_result<T, A, W, D>(
    lease: ActiveOpLease, result: WorkspaceEffect<T, A, W, D>,
) -> bool {
    result.lease == lease && result.originating_fence == lease_facts(&lease).2
        && evidence(&result) == (None, None, Seq::empty(), Seq::empty(), None)
}

pub open spec fn discard_result<T, A, W, D>(effect: &WorkspaceEffect<T, A, W, D>, result: bool) -> bool {
    let lease = lease_facts(&effect.lease);
    result == (lease.1 is CreateWorkspace && match effect.discarded_initialization {
        Some((id, fence)) => id@ == lease.0 && fence == lease.2,
        None => false,
    })
}

pub open spec fn apply_effect_result<T, A, W, D>(
    prior: Option<WorkspaceEffect<T, A, W, D>>,
    plan: LeasePlan,
    result: Result<Option<WorkspaceEffect<T, A, W, D>>, EffectConflict>,
) -> bool {
    match (plan, result) {
        (LeasePlan::Decline, Ok(None)) | (LeasePlan::Conflict, Err(_)) => true,
        (LeasePlan::Resume, Ok(kept)) => kept == prior,
        (LeasePlan::Replace(lease), Ok(Some(next))) => match prior {
            Some(old) => next.lease == lease && next.originating_fence == old.originating_fence
                && evidence(&next) == evidence(&old),
            None => initial_effect_result(lease, next),
        },
        (LeasePlan::Restart(lease), Ok(Some(next))) => match prior {
            Some(old) => next.lease == lease && next.originating_fence == lease_facts(&lease).2
                && evidence(&next) == evidence(&old),
            None => false,
        },
        (LeasePlan::Restart(_), Err(_)) => prior is None,
        _ => false,
    }
}


pub open spec fn memory_creation_result(
    preparation: MemoryPreparation, incumbent: Option<&ActiveOpLease>,
    operation_id: String, request: ClaimRequest, result: LeasePlan,
) -> bool {
    use crate::writer::creation_result;
    let first = preparation.preparing && !preparation.resolved_commit_present
        && !preparation.prepare_recovery_present && preparation.attempts == 0
        && !preparation.work_lease_present && preparation.next_work_fence == 1;
    match incumbent {
        Some(lease) => creation_result(
            CreationSnapshot::Existing { lease, custody: ObservedCustody::Memory },
            request,
            result,
        ),
        None if first => creation_result(CreationSnapshot::First { operation_id }, request, result),
        None => result is Decline,
    }
}

}
