verus! {
    pub open spec fn queued_agent_update_rule<T>(prepared: Option<T>, result: AgentUpdate<T>) -> bool {
        match result {
            AgentUpdate::Prepared(update) => prepared == Some(update),
            AgentUpdate::AddFence => prepared.is_none(),
        }
    }
}
