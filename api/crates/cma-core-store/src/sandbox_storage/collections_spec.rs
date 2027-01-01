verus! {
    pub open spec fn sandbox_startup_collections_rule(names: &StartupCollectionNames, result: [&str; 34]) -> bool {
        &&& result@[0]@ == names.settings@
        &&& result@[1]@ == names.budget@
        &&& result@[2]@ == "sandbox_sessions"@
        &&& result@[3]@ == "sandbox_retained_availability"@
        &&& result@[4]@ == "sandboxes"@
        &&& result@[5]@ == names.schema_floor@
        &&& result@[6]@ == names.credential_issuance@
        &&& result@[7]@ == names.workspaces@
        &&& result@[8]@ == names.worktrees@
        &&& result@[9]@ == "agents"@
        &&& result@[10]@ == names.access_tools@
        &&& result@[11]@ == names.access_requests@
        &&& result@[12]@ == names.reuse_bindings@
        &&& result@[13]@ == names.first_messages@
        &&& result@[14]@ == names.agent_log@
        &&& result@[15]@ == "agent_suggestions"@
        &&& result@[16]@ == "agent_channel_usage"@
        &&& result@[17]@ == "channel_usage_events"@
        &&& result@[18]@ == "agent_commands"@
        &&& result@[19]@ == names.agent_artifacts@
        &&& result@[20]@ == names.media_uploads@
        &&& result@[21]@ == names.sandbox_controls@
        &&& result@[22]@ == "agent_command_orders"@
        &&& result@[23]@ == names.resource_policies@
        &&& result@[24]@ == names.resource_shares@
        &&& result@[25]@ == names.share_commands@
        &&& result@[26]@ == "sandbox_events"@
        &&& result@[27]@ == names.usage_states@
        &&& result@[28]@ == names.usage_events@
        &&& result@[29]@ == names.sandbox_billing@
        &&& result@[30]@ == names.sandbox_admissions@
        &&& result@[31]@ == names.checkpoints@
        &&& result@[32]@ == names.warm_sandboxes@
        &&& result@[33]@ == names.native_prepared@
    }
}
