use super::{authority::Access, gate, writer_control, Result};

use crate::store::agent_log_segments::audit_command;
pub(super) use crate::store::agent_log_segments::audit_command::Action as AuditAction;

pub(super) enum Operation {
    Role(Access),
    Gate(gate::Command),
    ActiveProof(String),
    LegacyAnswer {
        agent: String,
        sequence: u64,
    },
    Audit {
        action: AuditAction,
        agent: String,
        id: String,
    },
}

impl Operation {
    pub(super) fn access(&self) -> Access {
        match self {
            Self::Role(access) => *access,
            Self::Gate(command) if matches!(command.action, writer_control::Action::Status) => {
                Access::GateRead
            }
            Self::Gate(_) => Access::GateWrite,
            Self::Audit { .. } => Access::Audit,
            Self::ActiveProof(_) => Access::ActiveProof,
            Self::LegacyAnswer { .. } => Access::LegacyAnswer,
        }
    }
}

pub(super) fn operation(arguments: &[String]) -> Result<Operation> {
    if gate::is_command(arguments) {
        return gate::parse(arguments).map(Operation::Gate);
    }
    if audit_command::is_command(arguments) {
        let command = audit_command::parse(arguments)?;
        return Ok(Operation::Audit {
            action: command.action,
            agent: command.agent_id,
            id: command.audit_id,
        });
    }
    let args: Vec<_> = arguments.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["--agent-log-legacy-answer-prepare", agent, sequence] if valid_agent(agent) => {
            let sequence = sequence
                .parse::<i64>()
                .ok()
                .filter(|seq| *seq >= 2)
                .ok_or("invalid legacy answer sequence")?;
            Ok(Operation::LegacyAnswer {
                agent: (*agent).into(),
                sequence: sequence as u64,
            })
        }
        ["--agent-log-active-proof-prepare", agent] if valid_agent(agent) => {
            Ok(Operation::ActiveProof((*agent).into()))
        }
        ["--print-agent-log-operator-role", kind] => Ok(Operation::Role(match *kind {
            "audit" => Access::Audit,
            "active-proof" => Access::ActiveProof,
            "legacy-answer" => Access::LegacyAnswer,
            "gate-read" => Access::GateRead,
            "gate-write" => Access::GateWrite,
            _ => return Err("unknown operator role"),
        })),
        _ => Err("unsupported Agent log operator arguments"),
    }
}

fn valid_agent(agent: &str) -> bool {
    !agent.is_empty()
        && agent.len() <= 512
        && !agent.starts_with('-')
        && agent != "*"
        && !agent.chars().any(|c| c.is_control() || c.is_whitespace())
}
