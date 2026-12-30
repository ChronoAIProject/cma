verus! {
    pub open spec fn reopen_write_rule<R>(current: bool, owner_restart: Option<R>, result: ReopenPlan<R>) -> bool {
        match result {
            ReopenPlan::Stale => !current,
            ReopenPlan::AgentThenSandbox(restart) => current && owner_restart == Some(restart),
            ReopenPlan::Sandbox => current && owner_restart.is_none(),
        }
    }
}
