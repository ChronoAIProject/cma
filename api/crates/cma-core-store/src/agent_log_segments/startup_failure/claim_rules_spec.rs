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

}
