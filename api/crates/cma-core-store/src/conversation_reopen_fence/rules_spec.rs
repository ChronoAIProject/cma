verus! {
    pub open spec fn reopen_write_rule<R, E>(
        validation: Result<(), E>, owner_restart: Option<R>, result: ReopenPlan<R>,
    ) -> bool {
        match result {
            ReopenPlan::Stale => validation.is_err(),
            ReopenPlan::AgentThenSandbox(restart) => validation is Ok && owner_restart == Some(restart),
            ReopenPlan::Sandbox => validation is Ok && owner_restart.is_none(),
        }
    }

    pub open spec fn restart_filter_rule<B>(input: RestartFilter<B>, plan: Seq<(&str, RestartValue<B>)>) -> bool {
        plan =~= seq![
            ("_id", RestartValue::Text(input.agent)),
            ("revision", RestartValue::Integer(input.revision)),
            ("op_lease", RestartValue::Bson(input.lease)),
            ("status", RestartValue::Text("restarting")),
            ("owner", RestartValue::Text(input.owner)),
            ("control_restart_active_v1.operation_id", RestartValue::Text(input.restart_operation)),
            ("agent_restart_dispatch.operation_id", RestartValue::Text(input.restart_operation)),
            ("agent_restart_dispatch.write_fence", RestartValue::Integer(input.fence)),
            ("agent_restart_dispatch.attachment.operation_id", RestartValue::Text(input.open_operation)),
            ("agent_restart_dispatch.attachment.request_sha256", RestartValue::Text(input.open_request_sha256)),
            ("$expr", RestartValue::Bson(input.live_lease)),
        ]
    }

    pub open spec fn reopen_match_rule(matched: u64, result: bool) -> bool {
        result <==> matched == 1
    }
}
