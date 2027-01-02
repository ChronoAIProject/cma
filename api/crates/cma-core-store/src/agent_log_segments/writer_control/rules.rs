//! The exact words of the operator's gate commands.
use crate::agent_log_storage::publication_admission::rules::GateName;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The largest policy file. One more byte is read, so that a longer file is refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const POLICY_FILE_BYTES: u64 = 49_152;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateFlag {
    Status,
    Replace,
    Close,
}

/// Only these three words are gate commands.
#[cfg_attr(verus_keep_ghost, verus_spec(flag => ensures gate_command_flag_rule(argument, flag)))]
pub fn gate_flag(argument: &str) -> Option<GateFlag> {
    if argument == "--agent-log-gate-status" {
        Some(GateFlag::Status)
    } else if argument == "--agent-log-gate-replace" {
        Some(GateFlag::Replace)
    } else if argument == "--agent-log-gate-close" {
        Some(GateFlag::Close)
    } else {
        None
    }
}

/// One gate command with its exact arguments.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateRequest<'a> {
    Status {
        gate: &'a str,
    },
    Close {
        gate: &'a str,
        revision: &'a str,
    },
    Replace {
        gate: &'a str,
        revision: &'a str,
        path: &'a str,
    },
    Usage,
}

/// Each command has its own number of arguments. Anything else only shows the usage.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures gate_command_request_rule(arguments@, request)))]
pub fn gate_request<'a>(arguments: &[&'a str]) -> GateRequest<'a> {
    if arguments.len() < 2 {
        return GateRequest::Usage;
    }
    let gate = arguments[1];
    match gate_flag(arguments[0]) {
        Some(GateFlag::Status) if arguments.len() == 2 => GateRequest::Status { gate },
        Some(GateFlag::Close) if arguments.len() == 3 => GateRequest::Close {
            gate,
            revision: arguments[2],
        },
        Some(GateFlag::Replace) if arguments.len() == 4 => GateRequest::Replace {
            gate,
            revision: arguments[2],
            path: arguments[3],
        },
        _ => GateRequest::Usage,
    }
}

/// Only these two gates have a name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures gate_command_name_rule(argument, name)))]
pub fn gate_name(argument: &str) -> Option<GateName> {
    if argument == "agent_log_segments_v1" {
        Some(GateName::Segments)
    } else if argument == "agent_log_capacity_recovery_v1" {
        Some(GateName::CapacityRecovery)
    } else {
        None
    }
}

/// `canonical` is the number formatted again. The last number has no successor.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures gate_command_revision_rule(revision, text, canonical, accepted),
))]
pub fn gate_revision(revision: i64, text: &str, canonical: &str) -> Option<i64> {
    if revision >= 0 && revision < i64::MAX && text == canonical {
        Some(revision)
    } else {
        None
    }
}
