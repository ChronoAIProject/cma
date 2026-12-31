verus! {

pub open spec fn names_each_other(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>) -> bool {
    worktree.agent matches Some(named) && (named@, worktree.id@) == (agent.id@, agent.worktree@)
}

pub open spec fn live_pair(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>) -> bool {
    agent.status@ != "deleted"@ && names_each_other(agent, worktree)
}

pub open spec fn backlink_present(agents: Seq<VictimAgent<'_>>, worktree: VictimWorktree<'_>) -> bool {
    worktree.agent is None || exists|j: int| 0 <= j < agents.len() && names_each_other(#[trigger] agents[j], worktree)
}

pub open spec fn settles_offline(agents: Seq<VictimAgent<'_>>, worktree: VictimWorktree<'_>) -> bool {
    worktree.status@ == "removed"@ || exists|j: int| 0 <= j < agents.len() && live_pair(#[trigger] agents[j], worktree)
}

pub open spec fn victim_pair_rule(agent: VictimAgent<'_>, worktree: VictimWorktree<'_>, paired: bool) -> bool {
    paired <==> names_each_other(agent, worktree)
}

pub open spec fn victim_admission_rule(agent: VictimAgent<'_>, worktree: Option<VictimWorktree<'_>>, admission: VictimAgentAdmission) -> bool {
    &&& (admission is RequireSettledDelete <==> agent.status@ == "deleted"@)
    &&& (admission is Live <==> (worktree matches Some(tree) && live_pair(agent, tree)))
}

pub open spec fn victim_backlinks_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, complete: bool) -> bool {
    complete <==> forall|i: int| 0 <= i < worktrees.len() ==> backlink_present(agents, #[trigger] worktrees[i])
}

pub open spec fn victims_terminal_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, terminal: bool) -> bool {
    terminal <==> {
        &&& forall|i: int| 0 <= i < agents.len() ==> (#[trigger] agents[i]).status@ == "deleted"@
        &&& forall|i: int| 0 <= i < worktrees.len() ==> (#[trigger] worktrees[i]).status@ == "removed"@
    }
}

pub open spec fn victims_offline_rule(agents: Seq<VictimAgent<'_>>, worktrees: Seq<VictimWorktree<'_>>, settles: bool) -> bool {
    settles <==> forall|i: int| 0 <= i < worktrees.len() ==> settles_offline(agents, #[trigger] worktrees[i])
}

}
