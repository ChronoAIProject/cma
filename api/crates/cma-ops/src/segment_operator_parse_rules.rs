//! Admission and database authority for the explicit Agent log operator command.
use crate::segment_operator_authority_rules::SegmentAccess;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("segment_operator_parse_rules_spec.rs");

/// The operator role parser accepts only the five public spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_role_rule(name@, result)))]
pub fn segment_operator_role(name: &str) -> Result<SegmentAccess, &'static str> {
    if name == "audit" {
        Ok(SegmentAccess::Audit)
    } else if name == "active-proof" {
        Ok(SegmentAccess::ActiveProof)
    } else if name == "legacy-answer" {
        Ok(SegmentAccess::LegacyAnswer)
    } else if name == "gate-read" {
        Ok(SegmentAccess::GateRead)
    } else if name == "gate-write" {
        Ok(SegmentAccess::GateWrite)
    } else {
        Err("unknown operator role")
    }
}

/// The original database spelling must be bounded and free of forbidden characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_database_rule(name, result)))]
pub fn segment_operator_database(name: &str) -> Result<(), &'static str> {
    if name.as_bytes().is_empty()
        || name.as_bytes().len() > 63
        || name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == segment_forbidden_database_character(character)))]
            |character| character.is_whitespace() || matches!(character, '/' | '\\' | '.' | '"' | '$' | '\0'),
        )
    {
        Err("invalid database name")
    } else {
        Ok(())
    }
}

/// Preserve the exact Agent identifier guard, including Unicode spacing and controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_agent_rule(agent@, result)))]
pub fn segment_operator_agent(agent: &str) -> bool {
    let bytes = agent.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 512
        && bytes[0] != b'-'
        && agent != "*"
        && !agent.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == segment_forbidden_agent_character(character)))]
            |character| character.is_whitespace() || matches!(character, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}

/// Bind an already parsed legacy answer sequence before any database access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_legacy_sequence_rule(observed, result)))]
pub fn segment_operator_legacy_sequence(observed: Option<i64>) -> Result<u64, &'static str> {
    match observed {
        Some(value) if value >= 2 => Ok(value as u64),
        _ => Err("invalid legacy answer sequence"),
    }
}

/// Prefix recognition also sends unrecognized operator flags to the operator refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_cli_selected_rule(first, result)))]
pub fn segment_operator_cli_selected(first: Option<&str>) -> bool {
    match first {
        Some(flag) => {
            let prefix = [
                b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-',
            ];
            flag.as_bytes().starts_with(&prefix) || flag == "--print-agent-log-operator-role"
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SegmentOperationInput<'a> {
    Gate,
    Audit,
    Role(SegmentAccess),
    ActiveProof(&'a str),
    LegacyAnswer { agent: &'a str, sequence: &'a str },
}

/// Select the owner of the argument parse, retaining the original borrowed inputs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_shape_rule(args@, result)))]
pub fn segment_operator_shape<'a>(
    args: &'a [String],
) -> Result<SegmentOperationInput<'a>, &'static str> {
    if args.is_empty() {
        return Err("unsupported Agent log operator arguments");
    }
    let flag = args[0].as_str();
    if flag == "--agent-log-gate-status"
        || flag == "--agent-log-gate-replace"
        || flag == "--agent-log-gate-close"
    {
        return Ok(SegmentOperationInput::Gate);
    }
    let audit_prefix = [
        b'-', b'-', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'-', b'a', b'u', b'd',
        b'i', b't', b'-',
    ];
    if flag.as_bytes().starts_with(&audit_prefix) {
        return Ok(SegmentOperationInput::Audit);
    }
    if flag == "--agent-log-legacy-answer-prepare"
        && args.len() == 3
        && segment_operator_agent(args[1].as_str())
    {
        return Ok(SegmentOperationInput::LegacyAnswer {
            agent: args[1].as_str(),
            sequence: args[2].as_str(),
        });
    }
    if flag == "--agent-log-active-proof-prepare"
        && args.len() == 2
        && segment_operator_agent(args[1].as_str())
    {
        return Ok(SegmentOperationInput::ActiveProof(args[1].as_str()));
    }
    if flag == "--print-agent-log-operator-role" && args.len() == 2 {
        return match segment_operator_role(args[1].as_str()) {
            Ok(access) => Ok(SegmentOperationInput::Role(access)),
            Err(error) => Err(error),
        };
    }
    Err("unsupported Agent log operator arguments")
}

/// Gate status uses read authority. Actions carrying a revision use write authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_operator_gate_access_rule(status, result)))]
pub fn segment_operator_gate_access(status: bool) -> SegmentAccess {
    if status {
        SegmentAccess::GateRead
    } else {
        SegmentAccess::GateWrite
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SegmentOperation<Gate, Audit> {
    Role(SegmentAccess),
    Gate(Gate),
    ActiveProof(String),
    LegacyAnswer {
        agent: String,
        sequence: u64,
    },
    Audit {
        action: Audit,
        agent: String,
        id: String,
    },
}

/// Use the gate command's own status tag and the original scope of the other actions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires segment_operator_status_observation(operation, observe_status),
    ensures segment_operator_access_rule(operation, observe_status, result)
))]
pub fn segment_operator_access<'a, Gate, Audit, Observe>(
    operation: &'a SegmentOperation<Gate, Audit>,
    observe_status: Observe,
) -> SegmentAccess
where
    Observe: FnOnce(&'a Gate) -> bool,
{
    match operation {
        SegmentOperation::Role(access) => *access,
        SegmentOperation::Gate(command) => segment_operator_gate_access(observe_status(command)),
        SegmentOperation::Audit { .. } => SegmentAccess::Audit,
        SegmentOperation::ActiveProof(_) => SegmentAccess::ActiveProof,
        SegmentOperation::LegacyAnswer { .. } => SegmentAccess::LegacyAnswer,
    }
}
