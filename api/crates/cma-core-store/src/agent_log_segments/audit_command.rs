//! Pure argument parsing. The shared operator dispatcher owns credentials,
//! authority preflight, deadlines and execution; parsing performs no I/O.

pub mod rules;

pub use rules::Action;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_command_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub action: Action,
    pub agent_id: String,
    pub audit_id: String,
}

/// Claim the command only when the first argument has the audit prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_dispatch_rule(arguments@, result),
))]
pub fn is_command(arguments: &[String]) -> bool {
    !arguments.is_empty() && rules::has_audit_prefix(arguments[0].as_str().as_bytes())
}

/// Reject the wrong operand count before resolving the action and validating identifiers.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_log_audit_parse_rule(arguments@, result),
))]
pub fn parse(arguments: &[String]) -> Result<Command, &'static str> {
    let Some((action, agent_id, audit_id)) = rules::operands(arguments) else {
        return Err("expected one audit action, Agent identifier and audit identifier");
    };
    let action = rules::action(action.as_str()).ok_or("unsupported Agent log audit action")?;
    if !rules::identifier(agent_id.as_str(), 512) || !rules::identifier(audit_id.as_str(), 128) {
        return Err("invalid Agent log audit identifier");
    }
    Ok(Command {
        action,
        agent_id: agent_id.clone(),
        audit_id: audit_id.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).into()).collect()
    }

    #[test]
    fn exact_actions_preserve_one_agent_and_audit_identity() {
        for (flag, action) in [
            ("--agent-log-audit-unit", Action::RunUnit),
            ("--agent-log-audit-cancel", Action::Cancel),
            ("--agent-log-audit-install", Action::Install),
        ] {
            let arguments = args(&[flag, "agt_fixture", "audit-fixture"]);
            assert!(is_command(&arguments));
            assert_eq!(
                parse(&arguments).unwrap(),
                Command {
                    action,
                    agent_id: "agt_fixture".into(),
                    audit_id: "audit-fixture".into(),
                }
            );
        }
    }

    #[test]
    fn malformed_actions_and_unbounded_identifiers_are_refused() {
        for values in [
            vec![],
            vec!["--agent-log-audit-unit"],
            vec!["--agent-log-audit-unit", "agt_fixture", "audit", "extra"],
            vec!["--agent-log-audit-reset", "agt_fixture", "audit"],
            vec!["--agent-log-audit-install", "*", "audit"],
            vec!["--agent-log-audit-unit", "agt_fixture", ""],
            vec!["--agent-log-audit-unit", "agt_fixture", "audit\nnext"],
            vec!["--agent-log-audit-unit", "agt_fixture", "--all"],
            vec!["--agent-log-audit-unit", "agt fixture", "audit"],
        ] {
            assert!(parse(&args(&values)).is_err());
        }
        for (agent, audit) in [
            ("a".repeat(513), "audit".into()),
            ("agt_fixture".into(), "b".repeat(129)),
        ] {
            assert!(parse(&args(&["--agent-log-audit-unit", &agent, &audit])).is_err());
        }
        assert!(!is_command(&[]));
        assert!(!is_command(&args(&["--migration-plan"])));
        assert!(is_command(&args(&["--agent-log-audit-unknown"])));
    }
}
