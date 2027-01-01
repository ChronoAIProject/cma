verus! {

pub open spec fn execution_cleanup_rule(admission: bool, execution: bool, held: bool) -> bool {
    !held <==> !admission && !execution
}

pub open spec fn execution_agent_rule(is_live: bool, is_stopping: bool, executes: bool) -> bool {
    executes <==> is_live && !is_stopping
}

pub open spec fn execution_claim_rule(proof: ClaimProof, current: bool) -> bool {
    current <==> {
        &&& proof.same_claim
        &&& !proof.has_ended
        &&& proof.lease_lives != Some(false)
    }
}

pub open spec fn execution_ready_rule(is_unchanged: bool, waits: bool, is_expired: bool, ready: bool) -> bool {
    ready <==> is_unchanged && waits && !is_expired
}

pub open spec fn execution_lane_rule(proof: LaneProof, free: bool) -> bool {
    free <==> {
        &&& !proof.is_leased
        &&& proof.order <= proof.last_order
        &&& proof.expired_fence matches Some(expired) ==> expired < proof.next_fence
    }
}

pub open spec fn execution_parent_rule(status: SandboxStatus, executes: bool) -> bool {
    !executes <==> status is Failed || status is Retiring || status is Retired
}

pub open spec fn execution_lineage_rule(proof: LineageProof<'_>, ready: bool) -> bool {
    ready <==> {
        &&& proof.workspace_is_ready
        &&& proof.worktree_is_ready
        &&& proof.workspace_sandbox@ == proof.sandbox@
        &&& proof.workspace_owner@ == proof.owner@
        &&& proof.worktree_agent matches Some(agent) && agent@ == proof.agent@
        &&& proof.worktree_workspace@ == proof.workspace@
        &&& proof.worktree_sandbox@ == proof.sandbox@
        &&& proof.worktree_owner@ == proof.owner@
    }
}

pub open spec fn execution_attempt_rule(attempts: Option<(u32, u32)>, is_fenced: bool, fits: bool) -> bool {
    fits <==> match attempts {
        Some((before, after)) => before != after ==> is_fenced,
        None => !is_fenced,
    }
}

pub open spec fn execution_owner_rule(owner: &ResourceOwner, named: &ResourceOwner, same: bool) -> bool {
    same <==> {
        ||| owner matches ResourceOwner::Person { subject: left } && named matches ResourceOwner::Person { subject: right } && left.0@ == right.0@
        ||| owner matches ResourceOwner::Organization { subject: left } && named matches ResourceOwner::Organization { subject: right } && left.0@ == right.0@
    }
}

} // verus!
