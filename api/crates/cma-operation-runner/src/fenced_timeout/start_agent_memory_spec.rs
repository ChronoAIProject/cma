verus! {

pub open spec fn memory_startup_hierarchy_result<Runtime>(
    agent: &str,
    owner: &str,
    status: WorktreeStatus,
    sandbox: MemoryStartupSandbox<'_, Runtime>,
    workspace: MemoryStartupWorkspace<'_>,
    worktree: MemoryStartupWorktree<'_>,
    accepted: bool,
) -> bool {
    let states = sandbox.status is Active && sandbox.runtime is Some
        && workspace.status is Ready && worktree.status as u8 == status as u8;
    let owners = (sandbox.owner@, workspace.owner@, worktree.owner@) == (owner@, owner@, owner@);
    let lineage = (workspace.sandbox@, worktree.sandbox@, worktree.workspace@)
        == (sandbox.id@, sandbox.id@, workspace.id@)
        && (worktree.agent matches Some(bound) && bound@ == agent@);
    let checkout = workspace.commit matches Some(commit)
        && (worktree.base@.len() == 0 || worktree.base@ == commit@);
    &&& (states && owners && lineage && checkout ==> accepted)
    &&& (accepted ==> states && owners && lineage && checkout)
}

pub open spec fn memory_startup_receiver_result(
    agent: &str, member: &str, protocol: u32,
    receiver: Option<OwnerIdentity<'_>>, current: Option<bool>, result: MemoryStartupReceiver,
) -> bool {
    let same_receiver = receiver matches Some(owner)
        && (owner.agent_id@, owner.instance_id@, owner.protocol) == (agent@, member@, protocol)
        && owner.epoch > 0;
    &&& (result is Unowned <==> receiver is None)
    &&& (result is ReadCurrent <==> same_receiver && current is None)
    &&& (result is Current <==> same_receiver && (current matches Some(answer) && answer))
    &&& (result matches MemoryStartupReceiver::Current(epoch) ==> epoch == receiver->Some_0.epoch)
    &&& (result is Refuse <==> receiver is Some && (!same_receiver || (current matches Some(answer) && !answer)))
}

pub open spec fn memory_ready_read_step_result(
    identity: bool, parents: Option<bool>, logs: Option<bool>, event: Option<bool>,
    command: Option<bool>, step: MemoryReadyReadStep,
) -> bool {
    let parents_done = identity && (parents matches Some(answer) && answer);
    let logs_done = parents_done && (logs matches Some(answer) && answer);
    let event_done = logs_done && (event matches Some(answer) && answer);
    &&& (step is Parents <==> identity && parents is None)
    &&& (step is Logs <==> parents_done && logs is None)
    &&& (step is Event <==> logs_done && event is None)
    &&& (step is Command <==> event_done && command is None)
    &&& ((step matches MemoryReadyReadStep::Answer(answer) && answer) <==> event_done && (command matches Some(answer) && answer))
    &&& ((step matches MemoryReadyReadStep::Answer(answer) && !answer) <==> !identity
        || (identity && (parents matches Some(answer) && !answer))
        || (parents_done && (logs matches Some(answer) && !answer))
        || (logs_done && (event matches Some(answer) && !answer))
        || (event_done && (command matches Some(answer) && !answer)))
}

#[verifier::prophetic]
pub open spec fn memory_ready_log_comparable<'a, Log, Eq: Fn(&'a Log, &'a Log) -> bool>(
    original: [&'a Log; 2], observed: Option<(Option<&'a Log>, Option<&'a Log>)>, compare: Eq,
) -> bool {
    observed matches Some((Some(first), Some(second))) ==> {
        &&& compare.requires((original[0], first))
        &&& compare.requires((original[1], second))
        &&& forall |a: bool, b: bool|
            #[trigger] compare.ensures((original[0], first), a)
            && #[trigger] compare.ensures((original[0], first), b) ==> a == b
        &&& forall |a: bool, b: bool|
            #[trigger] compare.ensures((original[1], second), a)
            && #[trigger] compare.ensures((original[1], second), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn memory_ready_logs_result<'a, Log, Eq: Fn(&'a Log, &'a Log) -> bool>(
    original: [&'a Log; 2], observed: Option<(Option<&'a Log>, Option<&'a Log>)>, compare: Eq,
    matches: bool,
) -> bool {
    match observed {
        Some((Some(first), Some(second))) =>
            exists |first_matches: bool| #[trigger] compare.ensures((original[0], first), first_matches)
                && (if first_matches { compare.ensures((original[1], second), matches) } else { !matches }),
        _ => !matches,
    }
}

#[verifier::prophetic]
pub open spec fn memory_ready_command_comparable<'a, Command, Eq: FnOnce(&'a Command, &'a Command) -> bool>(
    original: Option<(Option<u64>, &'a Command, Option<&'a Command>)>, compare: Eq,
) -> bool {
    original matches Some((_, expected, Some(observed))) ==>
        memory_ready_exact_record_comparable(expected, Some(observed), compare)
}

#[verifier::prophetic]
pub open spec fn memory_ready_command_result<'a, Command, Eq: FnOnce(&'a Command, &'a Command) -> bool>(
    fence: u64, original: Option<(Option<u64>, &'a Command, Option<&'a Command>)>,
    compare: Eq, matches: bool,
) -> bool {
    match original {
        None => matches,
        Some((Some(release), expected, Some(observed))) if release == fence =>
            compare.ensures((expected, observed), matches),
        Some(_) => !matches,
    }
}

#[verifier::prophetic]
pub open spec fn memory_ready_event_comparable<'a, Event, Eq: Fn(&'a Event, &'a Event) -> bool>(
    original: &'a Event, observed: Option<&'a [Event]>, compare: Eq,
) -> bool {
    observed matches Some(events) ==> {
        &&& forall |i: int| 0 <= i < events@.len()
            ==> #[trigger] compare.requires((original, &events@[i]))
        &&& forall |i: int, a: bool, b: bool| 0 <= i < events@.len()
            && #[trigger] compare.ensures((original, &events@[i]), a)
            && #[trigger] compare.ensures((original, &events@[i]), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn memory_ready_event_result<'a, Event, Eq: Fn(&'a Event, &'a Event) -> bool>(
    original: &'a Event, observed: Option<&'a [Event]>, compare: Eq, matches: bool,
) -> bool {
    match observed {
        None => !matches,
        Some(events) => {
            &&& (matches ==> exists |i: int| 0 <= i < events@.len()
                && #[trigger] compare.ensures((original, &events@[i]), matches))
            &&& (!matches ==> forall |i: int| 0 <= i < events@.len()
                ==> #[trigger] compare.ensures((original, &events@[i]), matches))
        },
    }
}

#[verifier::prophetic]
pub open spec fn memory_ready_exact_record_comparable<'a, Record, Eq: FnOnce(&'a Record, &'a Record) -> bool>(
    original: &'a Record, observed: Option<&'a Record>, compare: Eq,
) -> bool {
    observed matches Some(observed) ==> {
        &&& compare.requires((original, observed))
        &&& forall |a: bool, b: bool|
            #[trigger] compare.ensures((original, observed), a)
            && #[trigger] compare.ensures((original, observed), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn memory_startup_current_agent_result<'a, Agent, Eq: FnOnce(&'a Agent, &'a Agent) -> bool>(
    claimed: &'a Agent, observed: Option<&'a Agent>, sandbox_fence: Option<u64>,
    workspace_fence: Option<u64>, compare: Eq, matches: bool,
) -> bool {
    match observed {
        Some(observed) if sandbox_fence is None && workspace_fence is None =>
            compare.ensures((claimed, observed), matches),
        _ => !matches,
    }
}

pub open spec fn memory_startup_claim_step_result<'a, Agent: Copy, Parents: Copy, Journal: Copy>(
    facts: MemoryStartupClaimFacts<'a, Agent, Parents, Journal>,
    step: MemoryStartupClaimStep<'a, Agent, Parents, Journal>,
) -> bool {
    let read_agent = facts.placed && facts.agent is None;
    let agent_seen = facts.placed && (facts.agent matches Some(Some(_)));
    let receiver_seen = agent_seen && (facts.receiver matches Some(Some(_)));
    let due_seen = receiver_seen && (facts.due matches Some(answer) && answer);
    let parents_seen = due_seen && (facts.parents matches Some(Some(_)));
    let journal_seen = parents_seen && (facts.journal matches Some(Some(_)));
    let lease_selected = journal_seen && (facts.lease_choice matches Some(choice) && !(choice is Refuse));
    let lease_built = lease_selected && (facts.built_lease matches Some(Some(_)));
    let can_write = lease_built && (facts.checkout matches Some(checkout) && !(checkout is Exhausted));
    let agent = facts.agent->Some_0->Some_0;
    let receiver = facts.receiver->Some_0->Some_0;
    let parents = facts.parents->Some_0->Some_0;
    let journal = facts.journal->Some_0->Some_0;
    &&& (step is ReadAgent <==> read_agent)
    &&& (step is ReadReceiver <==> agent_seen && facts.receiver is None)
    &&& (step == MemoryStartupClaimStep::ReadReceiver(agent) <==> step is ReadReceiver)
    &&& (step is ReadDue <==> receiver_seen && facts.due is None)
    &&& (step == MemoryStartupClaimStep::ReadDue(agent, receiver) <==> step is ReadDue)
    &&& (step is ReadParents <==> due_seen && facts.parents is None)
    &&& (step == MemoryStartupClaimStep::ReadParents(agent, receiver) <==> step is ReadParents)
    &&& (step is ReadJournal <==> parents_seen && facts.journal is None)
    &&& (step == MemoryStartupClaimStep::ReadJournal(agent, receiver, parents) <==> step is ReadJournal)
    &&& (step is SelectLease <==> journal_seen && facts.lease_choice is None)
    &&& (step == MemoryStartupClaimStep::SelectLease(agent, receiver, parents, journal) <==> step is SelectLease)
    &&& (step is BuildLease <==> lease_selected && facts.built_lease is None)
    &&& (step == MemoryStartupClaimStep::BuildLease(facts.lease_choice->Some_0) <==> step is BuildLease)
    &&& (step is ReadCheckout <==> lease_built && facts.checkout is None)
    &&& (step is Write <==> can_write)
    &&& (step == MemoryStartupClaimStep::Write(facts.built_lease->Some_0->Some_0, facts.checkout->Some_0)
        <==> step is Write)
    &&& (step is Conflict <==> (lease_selected && facts.built_lease == Some(None))
        || (lease_built && (facts.checkout matches Some(MemoryStartupCheckout::Exhausted))))
    &&& (step is Decline <==> !facts.placed || facts.agent == Some(None)
        || (agent_seen && facts.receiver == Some(None))
        || (receiver_seen && (facts.due matches Some(answer) && !answer))
        || (due_seen && facts.parents == Some(None))
        || (parents_seen && facts.journal == Some(None))
        || (journal_seen && (facts.lease_choice matches Some(MemoryStartupLease::Refuse))))
}

}
