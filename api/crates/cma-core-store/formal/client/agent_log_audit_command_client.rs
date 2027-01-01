use cma_core_store::agent_log_segments::audit_command::rules::{
    action, has_audit_prefix, identifier, operands, Action,
};
use cma_core_store::agent_log_segments::audit_command::{is_command, parse};
use vstd::prelude::*;

verus! {

fn only_the_first_literal_prefix_claims_the_audit_command() {
    let prefix = [
        b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-', b'a', b'u', b'd',
        b'i', b't', b'-',
    ];
    let mut foreign_prefix = prefix;
    foreign_prefix[2] = b'x';
    let command = has_audit_prefix(&prefix);
    let foreign = has_audit_prefix(&foreign_prefix);
    assert(command && !foreign); // checks agent_log_audit_prefix_rule with only_the_first_literal_prefix_claims_the_audit_command in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
}

fn audit_actions_distinguish_the_three_original_spellings() {
    proof {
        reveal_strlit("--agent-log-audit-unit");
        reveal_strlit("--agent-log-audit-cancel");
        reveal_strlit("--agent-log-audit-install");
        reveal_strlit("--agent-log-audit-reset");
    }
    let run = action("--agent-log-audit-unit");
    let cancel = action("--agent-log-audit-cancel");
    let install = action("--agent-log-audit-install");
    let wrong = action("--agent-log-audit-reset");
    assert((run matches Some(Action::RunUnit)) && (cancel matches Some(Action::Cancel)) // checks agent_log_audit_action_rule with audit_actions_distinguish_the_three_original_spellings in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
        && (install matches Some(Action::Install)) && wrong is None);
}

fn wildcard_and_empty_identifiers_are_refused() {
    proof {
        reveal_strlit("*");
        reveal_strlit("");
    }
    let wildcard = identifier("*", 512);
    let empty = identifier("", 128);
    assert(!wildcard && !empty); // checks agent_log_audit_identifier_rule with wildcard_and_empty_identifiers_are_refused in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
}

fn operand_order_requires_all_three_original_values() {
    let all = ["action", "agent", "audit"];
    let short = ["action", "agent"];
    let exact = operands(&all);
    let missing = operands(&short);
    assert(exact == Some((&"action", &"agent", &"audit")) && missing == None); // checks agent_log_audit_operands_rule with operand_order_requires_all_three_original_values in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
}

fn dispatch_reads_only_operand_zero(first: String, late: String)
    requires
        vstd::utf8::encode_utf8(first@).len() < 18,
        vstd::utf8::encode_utf8(late@).take(18) =~= seq![
            b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l',
            b'o', b'g', b'-', b'a', b'u', b'd', b'i', b't', b'-',
        ],
        vstd::utf8::encode_utf8(late@).len() >= 18,
{
    let exact = is_command(&[late.clone()]);
    let displaced = is_command(&[first, late]);
    let absent = is_command(&[]);
    assert(exact && !displaced && !absent); // checks agent_log_audit_dispatch_rule with dispatch_reads_only_operand_zero in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
}

fn parse_keeps_identifiers_and_returns_first_refusal(agent: String, audit: String)
    requires
        0 < vstd::utf8::encode_utf8(agent@).len() <= 512,
        0 < vstd::utf8::encode_utf8(audit@).len() <= 128,
        agent@ != "*"@ && audit@ != "*"@,
        vstd::utf8::encode_utf8(agent@)[0] != b'-',
        vstd::utf8::encode_utf8(audit@)[0] != b'-',
        forall |i: int| 0 <= i < agent@.len() ==> {
            let scalar = #[trigger] agent@[i];
            !scalar.is_whitespace() && scalar as u32 >= 32
                && !(127 <= scalar as u32 <= 159)
        },
        forall |i: int| 0 <= i < audit@.len() ==> {
            let scalar = #[trigger] audit@[i];
            !scalar.is_whitespace() && scalar as u32 >= 32
                && !(127 <= scalar as u32 <= 159)
        },
{
    proof {
        reveal_strlit("--agent-log-audit-install");
        reveal_strlit("--agent-log-audit-unit");
        reveal_strlit("--agent-log-audit-cancel");
        reveal_strlit("unknown");
    }
    let ghost original_agent = agent@;
    let ghost original_audit = audit@;
    let exact = ["--agent-log-audit-install".to_string(), agent, audit];
    let invalid = ["unknown".to_string(), "*".to_string(), "*".to_string()];
    let outcome = parse(&exact);
    let unsupported = parse(&invalid);
    let missing = parse(&[]);
    assert(outcome matches Ok(command) // checks agent_log_audit_parse_rule with parse_keeps_identifiers_and_returns_first_refusal in agent_log_audit_command::audit_parser_keeps_exact_operands_and_refusal_order
        && command.action == Action::Install
        && command.agent_id@ == original_agent && command.audit_id@ == original_audit
        && (unsupported matches Err(message) && message@ == "unsupported Agent log audit action"@)
        && (missing matches Err(message)
            && message@ == "expected one audit action, Agent identifier and audit identifier"@));
}

}
