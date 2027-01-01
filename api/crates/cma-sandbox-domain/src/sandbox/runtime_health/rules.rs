//! Decide whether a reported process belongs to a Sandbox, and whether its first boot is recorded.

use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a Sandbox holds and what its runtime reports about one process.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ObservedProcess<'a> {
    pub credential_delivered: bool,
    pub credential_ready: bool,
    pub agent_processes: u16,
    /// Whether the report names this Sandbox, generation and home. Absent while one of them is unknown.
    pub identity_matches: Option<bool>,
    pub recorded_boot: Option<&'a str>,
    pub observed_boot: &'a str,
}

/// What is known when a boot is to be recorded. The times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct BootObservation {
    /// Whether the report is about the recorded process. Absent when the Sandbox has another binding.
    pub same_process: Option<bool>,
    pub at: Option<u64>,
    pub updated_at: Option<u64>,
    pub recorded: bool,
    pub revision: u64,
}

/// What recording a boot changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootRecord {
    Keep,
    Write { revision: u64 },
}

// Rule — A report is refused unless it names this Sandbox, and while it runs Agents without the credential it was given. It shows the same process while no boot or exactly this boot is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures observed_process_rule(process, same)))]
pub fn observed_process(process: ObservedProcess<'_>) -> Option<bool> {
    let without_credential =
        process.credential_delivered && !process.credential_ready && process.agent_processes != 0;
    if without_credential || !matches!(process.identity_matches, Some(true)) {
        return None;
    }
    match process.recorded_boot {
        Some(recorded) => Some(recorded == process.observed_boot),
        None => Some(true),
    }
}

// Rule — Only the same process of the expected binding records its boot, and not before the last change. A recorded boot stays, and the first one counts one revision.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures boot_record_rule(observation, record)))]
pub fn boot_record(observation: BootObservation) -> Option<BootRecord> {
    let current = match (observation.at, observation.updated_at) {
        (Some(at), Some(updated_at)) => updated_at <= at,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if !current || !matches!(observation.same_process, Some(true)) {
        None
    } else if observation.recorded {
        Some(BootRecord::Keep)
    } else if observation.revision == u64::MAX {
        None
    } else {
        Some(BootRecord::Write {
            revision: observation.revision + 1,
        })
    }
}

/// Read the process report only for the exact expected binding.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures boot_binding_match_rule(retained, expected, matches)))]
pub fn boot_binding_matches(retained: Option<&RuntimeBinding>, expected: &RuntimeBinding) -> bool {
    match retained {
        Some(retained) => same_runtime_binding(retained, expected),
        None => false,
    }
}
