verus! {

use vstd::prelude::proof;

pub open spec fn agent_log_audit_prefix_rule(argument: Seq<u8>, result: bool) -> bool {
    let prefix = AUDIT_PREFIX@;
    result <==> (argument.len() >= prefix.len()
        && argument.take(prefix.len() as int) =~= prefix)
}

pub open spec fn agent_log_audit_action_rule(flag: Seq<char>, result: Option<Action>) -> bool {
    match result {
        Some(Action::RunUnit) => flag == "--agent-log-audit-unit"@,
        Some(Action::Cancel) => flag == "--agent-log-audit-cancel"@,
        Some(Action::Install) => flag == "--agent-log-audit-install"@,
        None => flag != "--agent-log-audit-unit"@ && flag != "--agent-log-audit-cancel"@
            && flag != "--agent-log-audit-install"@,
    }
}

pub open spec fn invalid_scalar(value: char) -> bool {
    value.is_whitespace() || (value as u32) < 32 || 127 <= (value as u32) <= 159
}

pub open spec fn agent_log_audit_identifier_rule(
    value: Seq<char>, maximum: usize, result: bool,
) -> bool {
    let bytes = vstd::utf8::encode_utf8(value);
    result <==> (0 < bytes.len() <= maximum && value != "*"@ && bytes[0] != b'-'
        && forall|i: int| 0 <= i < value.len() ==> !invalid_scalar(#[trigger] value[i]))
}

pub open spec fn agent_log_audit_operands_rule<T>(
    arguments: Seq<T>, result: Option<(&T, &T, &T)>,
) -> bool {
    match result {
        Some((action, agent, audit)) => arguments.len() == 3
            && *action == arguments[0] && *agent == arguments[1] && *audit == arguments[2],
        None => arguments.len() != 3,
    }
}

}
