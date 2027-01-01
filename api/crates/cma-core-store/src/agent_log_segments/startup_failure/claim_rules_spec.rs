use cma_sandbox_domain::lease::lease_facts;

verus! {

#[verifier::prophetic]
pub open spec fn startup_claim_rule<'a, F: Fn(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    leases: (&'a ActiveOpLease, &'a ActiveOpLease), agent: &ClaimedAgent<'_>, parents: &ClaimedParents<'_>,
    runtime: Option<ClaimedRuntime<'_>>, receiver: Option<u64>, context: &ReceiverClaim<'_>, same_lease: F,
    matches: bool,
) -> bool {
    let rows = {
        &&& lease_facts(leases.0).1 is StartAgent
        &&& agent.status is Starting
        &&& (parents.sandbox@, agent.sandbox@) == (context.sandbox@, context.sandbox@)
        &&& (agent.workspace@, agent.worktree@) == (parents.workspace@, parents.worktree@)
        &&& parents.worktree_agent matches Some(id) && id@ == agent.id@
        &&& context.resource matches ReceiverResource::Agent(id) && id@ == agent.id@
    };
    let bound = {
        &&& receiver == Some(context.epoch)
        &&& runtime matches Some(runtime) && {
            &&& runtime.generation == Some(context.generation)
            &&& context.target matches ReceiverQuiescence::AgentSlot { runtime: id, boot, slot, fence } && {
                &&& (id@, slot@, fence) == (runtime.id@, agent.id@, lease_facts(leases.0).2)
                &&& runtime.boot matches Some(current) && current@ == boot@
            }
        }
    };
    &&& (!(rows && bound) ==> !matches)
    &&& (crate::rules::single_answer(same_lease, leases) && rows && bound ==> same_lease.ensures(leases, matches))
}

pub open spec fn startup_clock_rule(phase: OpExecPhase, clock: LeaseClock) -> bool {
    clock is LiveBeforeDeadline <==> phase is Executing
}

/// A write is open only while the operation is current, and closed without asking for it.
pub open spec fn open_while_current(answer: ScopeAnswer<bool>, open: bool) -> bool {
    answer == if open { ScopeAnswer::IfCurrent { current: true, lapsed: false } } else { ScopeAnswer::Final(false) }
}

#[verifier::prophetic]
pub open spec fn startup_parents_rule<R, H, W, T, FR: FnOnce(&R, &R) -> bool, FH: FnOnce(&H, &H) -> bool,
    FW: FnOnce(&W, &W) -> bool, FT: FnOnce(&T, &T) -> bool>(
    held: &StartupParents<'_, R, H, W, T>, claimed: &StartupParents<'_, R, H, W, T>, same: (FR, FH, FW, FT),
    admitted: ScopeAnswer<bool>,
) -> bool {
    let fences = (held.sandbox_fence, held.workspace_fence) == (claimed.sandbox_fence, claimed.workspace_fence);
    if admitted is IfCurrent {
        &&& fences && open_while_current(admitted, true)
        &&& same.0.ensures((held.runtime, claimed.runtime), true) && same.1.ensures((held.home, claimed.home), true)
        &&& same.2.ensures((held.workspace, claimed.workspace), true)
        &&& same.3.ensures((held.worktree, claimed.worktree), true)
    } else {
        &&& open_while_current(admitted, false)
        &&& {
            ||| !fences
            ||| same.0.ensures((held.runtime, claimed.runtime), false) || same.1.ensures((held.home, claimed.home), false)
            ||| same.2.ensures((held.workspace, claimed.workspace), false)
            ||| same.3.ensures((held.worktree, claimed.worktree), false)
        }
    }
}

#[verifier::prophetic]
pub open spec fn startup_hold_admission_rule<L: FnOnce() -> bool, M: FnOnce() -> bool>(
    phase: OpExecPhase, same_lease: L, claimed: M, admitted: ScopeAnswer<bool>,
) -> bool {
    &&& open_while_current(admitted, admitted is IfCurrent)
    &&& if admitted is IfCurrent {
        phase is Executing && same_lease.ensures((), true) && claimed.ensures((), true)
    } else {
        !(phase is Executing) || same_lease.ensures((), false) || claimed.ensures((), false)
    }
}

}
