//! Parse operator control arguments. The shared CLI verifies authority, schema
//! and topology before invoking the returned action. Never run from startup.
use super::{
    rules::{gate_flag, gate_name, gate_request, gate_revision, GateRequest, POLICY_FILE_BYTES},
    Action,
};
use crate::agent_log_segments::writer_gate::{GateName, Policy};
use std::{fs::File, io::Read};

pub struct Command {
    pub name: GateName,
    pub action: Action,
}

// formal: core — Claim only the three exact gate commands. | Standard library | Look at the first argument. | agent_log_segments::writer_control::rules::gate_flag
pub fn is_command(arguments: &[String]) -> bool {
    let Some(argument) = arguments.first() else {
        return false;
    };
    gate_flag(argument).is_some()
}

// formal: core — Read one exact gate command with its explicit revision. | Standard library | Refuse another form before any file is opened and read a policy file up to one byte past its limit. | agent_log_segments::writer_control::rules::gate_request
pub fn parse(arguments: &[String]) -> Result<Command, &'static str> {
    let args = arguments.iter().map(String::as_str).collect::<Vec<_>>();
    let (gate, action) = match gate_request(&args) {
        GateRequest::Status { gate } => (gate, Action::Status),
        GateRequest::Close { gate, revision } => (
            gate,
            Action::Close {
                expected_revision: revision_number(revision)?,
            },
        ),
        GateRequest::Replace {
            gate,
            revision,
            path,
        } => {
            let expected_revision = revision_number(revision)?;
            let file = File::open(path).map_err(|_| "gate policy file unavailable")?;
            let mut json = String::new();
            file.take(POLICY_FILE_BYTES + 1)
                .read_to_string(&mut json)
                .map_err(|_| "gate policy is not UTF-8")?;
            let policy = Policy::parse(&json).map_err(|_| "invalid gate policy")?;
            (
                gate,
                Action::Replace {
                    expected_revision,
                    policy,
                },
            )
        }
        GateRequest::Usage => return Err("usage: --agent-log-gate-status NAME | --agent-log-gate-close NAME REVISION | --agent-log-gate-replace NAME REVISION POLICY_FILE"),
    };
    Ok(Command {
        name: known_gate(gate)?,
        action,
    })
}

// formal: core — Name one of the two gates. | Standard library | Refuse another name after the action is read. | agent_log_segments::writer_control::rules::gate_name
fn known_gate(gate: &str) -> Result<GateName, &'static str> {
    gate_name(gate).ok_or("unknown Agent log gate")
}

// formal: core — Accept a revision only in its canonical decimal form and below the last one. | Standard library | Parse the text and format the number again. | agent_log_segments::writer_control::rules::gate_revision
fn revision_number(value: &str) -> Result<i64, &'static str> {
    let revision = value.parse::<i64>().map_err(|_| "invalid gate revision")?;
    gate_revision(revision, value, &revision.to_string()).ok_or("invalid gate revision")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_requires_exact_gate_and_explicit_cas_revision() {
        let args = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        assert!(parse(&args(&["--agent-log-gate-status", "agent_log_segments_v1"])).is_ok());
        assert!(parse(&args(&[
            "--agent-log-gate-close",
            "agent_log_capacity_recovery_v1",
            "0"
        ]))
        .is_ok());
        for bad in ["-1", "01", "+1", " 1", "9223372036854775807"] {
            assert!(parse(&args(&[
                "--agent-log-gate-close",
                "agent_log_segments_v1",
                bad
            ]))
            .is_err());
        }
        assert!(parse(&args(&["--agent-log-gate-close", "agent_log_segments_v1"])).is_err());
        assert!(parse(&args(&["--agent-log-gate-status", "unknown"])).is_err());
        assert!(parse(&args(&["--migrate-agent-log-segments"])).is_err());
    }
}
