use cma_core_store::agent_log_segments::audit_command::{is_command, parse, Action, Command};

fn args(action: &str, agent: &str, audit: &str) -> [String; 3] {
    [action.into(), agent.into(), audit.into()]
}

#[test]
fn audit_parser_keeps_exact_operands_and_refusal_order() {
    let exact = args(
        "--agent-log-audit-install",
        &"é".repeat(256),
        &"a".repeat(128),
    );
    assert_eq!(
        parse(&exact),
        Ok(Command {
            action: Action::Install,
            agent_id: "é".repeat(256),
            audit_id: "a".repeat(128),
        })
    );
    assert!(is_command(&exact));
    let unsupported = args("--agent-log-audit-reset", "*", "*");
    assert!(is_command(&unsupported));
    assert_eq!(
        parse(&unsupported),
        Err("unsupported Agent log audit action")
    );
    assert_eq!(
        parse(&unsupported[..2]),
        Err("expected one audit action, Agent identifier and audit identifier")
    );
    for invalid in ["a\u{0085}b", "a\u{2003}b", "a\u{001f}b", "-other", "*"] {
        assert_eq!(
            parse(&args("--agent-log-audit-unit", invalid, "audit")),
            Err("invalid Agent log audit identifier")
        );
    }
    assert_eq!(
        parse(&args("--agent-log-audit-unit", &"é".repeat(257), "audit")),
        Err("invalid Agent log audit identifier")
    );
    assert_eq!(
        parse(&args("--agent-log-audit-unit", "agent", &"a".repeat(129))),
        Err("invalid Agent log audit identifier")
    );
    assert!(!is_command(&args("run", "--agent-log-audit-unit", "audit")));
}
