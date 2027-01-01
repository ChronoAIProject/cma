verus! {

pub open spec fn place_view(place: Place<'_>) -> (Seq<char>, Seq<char>, Seq<char>) {
    (place.owner@, place.sandbox@, place.workspace@)
}

pub open spec fn created_together(parent: Created<'_>, agent: Created<'_>) -> bool {
    place_view(parent.place) == place_view(agent.place)
        && (parent.operation matches Some(create) && agent.operation matches Some(own) && create@ == own@)
}

pub open spec fn unclaimed_start(lease: &LeaseObservation<'_>, operation: Option<&str>) -> bool {
    (operation matches Some(create) && lease.id@ == create@)
        && lease.kind is StartAgent && lease.phase is Executing
        && lease.owner@ == "unclaimed"@ && lease.fence == 1
}

pub open spec fn bootstrap_step_rule(parent: Created<'_>, agent: Created<'_>, row: AgentRow, step: BootstrapStep) -> bool {
    let untouched = row.never_opened && !row.receiver && !row.runtime && !row.stop_requested && !row.work_leased;
    let own = untouched && created_together(parent, agent);
    let ended = row.status is Stopped || row.status is Deleted || row.status is Failed;
    &&& step is Fail <==> own && row.status is Starting && row.operating
    &&& step is Settled <==> own && ended && !row.operating && !row.message_open
}

pub open spec fn bootstrap_end_rule(
    parent: FailedParent<'_>, agent: WaitingAgent<'_>, lease: Option<&LeaseObservation<'_>>, tree: EmptyTree<'_>, ends: bool,
) -> bool {
    ends <==> {
        &&& parent.status is Failed && created_together(parent.created, agent.created)
        &&& agent.status is Starting && !agent.stop_requested && !agent.work_leased && agent.runtime_unused
        &&& lease matches Some(lease) && unclaimed_start(lease, parent.created.operation)
        &&& tree.id@ == agent.worktree@ && (tree.agent matches Some(holder) && holder@ == agent.id@)
        &&& tree.status is Creating && tree.empty && place_view(tree.place) == place_view(agent.created.place)
    }
}

pub open spec fn bootstrap_command_rule(recorded: bool, pending: bool, message: bool, fits: bool) -> bool {
    fits <==> recorded == message && pending == message
}

pub open spec fn same_place_rule(left: Place<'_>, right: Place<'_>, same: bool) -> bool {
    same == (place_view(left) == place_view(right))
}

}
