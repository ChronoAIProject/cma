verus! {

pub open spec fn agent_log_audit_dispatch_rule(arguments: Seq<String>, result: bool) -> bool {
    if arguments.len() == 0 {
        !result
    } else {
        rules::agent_log_audit_prefix_rule(vstd::utf8::encode_utf8(arguments[0]@), result)
    }
}

pub open spec fn agent_log_audit_parse_rule(
    arguments: Seq<String>,
    result: Result<Command, &'static str>,
) -> bool {
    if arguments.len() != 3 {
        result matches Err(message)
            && message@ == "expected one audit action, Agent identifier and audit identifier"@
    } else {
        let flag = arguments[0]@;
        if rules::agent_log_audit_action_rule(flag, None) {
            result matches Err(message) && message@ == "unsupported Agent log audit action"@
        } else if !rules::agent_log_audit_identifier_rule(arguments[1]@, 512, true)
            || !rules::agent_log_audit_identifier_rule(arguments[2]@, 128, true)
        {
            result matches Err(message) && message@ == "invalid Agent log audit identifier"@
        } else {
            result matches Ok(command) && rules::agent_log_audit_action_rule(flag, Some(command.action))
                && command.agent_id@ == arguments[1]@ && command.audit_id@ == arguments[2]@
        }
    }
}

}
