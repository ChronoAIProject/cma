verus! {

pub open spec fn removal_child_rows_result<Row, Tree, Agent, Error>(
    workspace: RemovalChildScope<'_>,
    observation: ChildRows<'_, Row, Tree, Agent, Error>,
    action: ChildRowsAction<Row, Tree, Agent, Error>,
) -> bool {
    use ChildRows as Observation;
    use ChildRowsAction as Action;

    match observation {
        Observation::WorktreeRow(row) => match row {
            Some(value) => action == Action::DecodeWorktree(value),
            None => action is ReadAgent,
        },
        Observation::Worktree(Ok(child)) => {
            let belongs = (child.workspace.0@, child.sandbox.0@, child.owner.0@)
                == (workspace.workspace_id@, workspace.sandbox_id@, workspace.owner@);
            &&& (belongs ==> action == Action::InsertWorktree(child.tree))
            &&& (!belongs ==> action is ForeignWorktree)
        },
        Observation::AgentRow(row) => match row {
            Some(value) => action == Action::DecodeAgent(value),
            None => action is CheckBacklinks,
        },
        Observation::Agent(Ok(agent), row) => action == Action::QualifyAgent(agent, row),
        Observation::Admission(agent, verdict) => {
            &&& (verdict is Accepted ==> action == Action::AppendAgent(agent))
            &&& (verdict is Unsettled ==> action is Conflict)
            &&& (verdict is Foreign ==> action is ForeignAgent)
        },
        Observation::Backlinks(agents, trees) => {
            &&& (action is Complete || action is Conflict)
            &&& super::rules::victim_backlinks_rule(agents@, trees@, action is Complete)
        },
        Observation::Worktree(Err(error)) | Observation::Agent(Err(error), _) =>
            action == Action::DecodeFailed(error),
    }
}

}
