// The exact choices of a Restart whose Agent is ready again.

verus! {

pub open spec fn restart_ready_text(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(value) && value@ == expected@
}

pub open spec fn restart_ready_same_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn restart_ready_origin_rule(left: &EffectOrigin<'_>, right: &EffectOrigin<'_>, same: bool) -> bool {
    same <==> {
        &&& left.fence == right.fence
        &&& left.sandbox@ == right.sandbox@
        &&& left.generation == right.generation
        &&& left.home@ == right.home@
        &&& left.boot@ == right.boot@
        &&& restart_ready_same_text(left.workspace, right.workspace)
    }
}

#[verifier::prophetic]
pub open spec fn restart_ready_reply_rule<F: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>,
    agent: &ReopenedAgent<'_>,
    key: &str,
    effect: &RestartEffect<'_>,
    reply: &ReopenReply<'_>,
    sealed: F,
    answered: bool,
) -> bool {
    let executing = lease.kind is RestartAgent && lease.phase is Executing && lease.fence != 0;
    let replied = {
        &&& reply.authority == lease.fence
        &&& reply.slot@ == agent.id@
        &&& reply.key@ == key@
        &&& reply.origin.fence == lease.origin
        &&& restart_ready_text(reply.origin.workspace, agent.workspace)
    };
    let pinned = {
        &&& effect.operation@ == lease.id@
        &&& effect.write_fence == lease.fence
        &&& restart_ready_origin_rule(&effect.origin, &reply.origin, true)
        &&& effect.key@ == key@
        &&& effect.attachment_key@ == key@
    };
    if executing && replied && pinned {
        sealed.ensures((), answered)
    } else {
        !answered
    }
}

pub open spec fn restart_ready_idle_rule(
    same_agent: bool,
    agent: &ReopenedAgent<'_>,
    parents: &ReopenParents,
    worktree_revision: u64,
    idle: bool,
) -> bool {
    idle <==> {
        &&& same_agent
        &&& agent.stop is None
        &&& agent.active_turn is None
        &&& parents.sandbox is Active
        &&& parents.workspace is Ready
        &&& parents.worktree is Ready
        &&& parents.worktree_revision == worktree_revision
    }
}

#[verifier::prophetic]
pub open spec fn restart_ready_source_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    agent: &ReopenedAgent<'_>,
    source: &RestartedFrom<'_>,
    reply: &ReopenReply<'_>,
    effect: &RestartEffect<'_>,
    retained: F,
    pinned: G,
    continues: bool,
) -> bool {
    let same = {
        &&& reply.origin.sandbox@ == source.sandbox@
        &&& reply.origin.generation == source.generation
        &&& reply.origin.boot@ == source.boot@
        &&& reply.origin.home@ == source.home@
        &&& reply.conversation@ == source.conversation@
        &&& restart_ready_text(agent.conversation, source.conversation)
        &&& restart_ready_text(effect.resume, source.conversation)
    };
    if !same {
        !continues
    } else if continues {
        retained.ensures((), true) && pinned.ensures((), true)
    } else {
        retained.ensures((), false) || pinned.ensures((), false)
    }
}

pub open spec fn restart_ready_time_rule(
    renewed: bool,
    held: u64,
    fence: u64,
    updated: Option<u64>,
    published: Option<u64>,
    publishable: bool,
) -> bool {
    let ordered = match (updated, published) {
        (Some(updated), Some(published)) => updated <= published,
        _ => false,
    };
    publishable <==> renewed && held <= fence && ordered
}

pub open spec fn restart_ready_entries_rule(last: u64, entries: Option<(u64, u64)>) -> bool {
    match entries {
        Some((opened, ready)) => opened == last + 1 && ready == last + 2,
        None => last + 2 > u64::MAX,
    }
}

pub open spec fn restart_ready_step_rule(current: AgentStatus, next: AgentStatus, finishes: bool) -> bool {
    finishes <==> current is Restarting && next is Ready
}

#[verifier::prophetic]
pub open spec fn restart_ready_hold_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    lineage: JudgedLineage,
    guards: &RestartReadyGuards,
    written: F,
    retained: G,
    held: bool,
) -> bool {
    if !(lineage is Authorized && guards.parent && guards.checkout) {
        !held
    } else if held {
        written.ensures((), true) && retained.ensures((), true)
    } else {
        written.ensures((), false) || retained.ensures((), false)
    }
}

}
