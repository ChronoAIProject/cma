verus! {
    pub open spec fn message_snapshot_key_rule(id: &str, result: (&str, &str)) -> bool {
        result.0@ == "_id"@ && result.1@ == id@
    }

    pub open spec fn message_snapshot_order_rule<T>(row: Option<T>, result: Option<(AgentRow<T>, CheckpointRow<T>)>) -> bool {
        match result {
            Some((agent, checkpoint)) => row == Some(agent.0) && row == Some(checkpoint.0),
            None => row.is_none(),
        }
    }

    pub open spec fn message_commit_plan_rule(publication: Publication, mutation: bool, plan: CommitPlan) -> bool {
        plan.platform_lock == mutation
            && (plan.prepare_adoption <==> publication == Publication::Live && mutation)
            && (plan.expect_agent_on_readback <==> publication != Publication::Other)
    }
}
