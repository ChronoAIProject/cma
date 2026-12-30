//! BSON and JSON spellings for the persisted Agent access phases.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::AgentAccessPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("phase_encoding_spec.rs");

#[derive(Serialize, Deserialize)]
#[serde(rename = "AgentAccessPhase", rename_all = "snake_case")]
enum PhaseEncoding {
    Pending,
    Connecting,
    WaitingQuiet,
    Updating,
    Pausing,
    Granting,
    Reviving,
    Notifying,
    Succeeded,
    Denied,
    Failed,
}

const WIRE_PHASES: [PhaseEncoding; 11] = [
    PhaseEncoding::Pending,
    PhaseEncoding::Connecting,
    PhaseEncoding::WaitingQuiet,
    PhaseEncoding::Updating,
    PhaseEncoding::Pausing,
    PhaseEncoding::Granting,
    PhaseEncoding::Reviving,
    PhaseEncoding::Notifying,
    PhaseEncoding::Succeeded,
    PhaseEncoding::Denied,
    PhaseEncoding::Failed,
];

#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures phase_to_wire_rule(phase, index)))]
pub fn phase_wire_index(phase: AgentAccessPhase) -> usize {
    match phase {
        AgentAccessPhase::Pending => 0,
        AgentAccessPhase::Connecting => 1,
        AgentAccessPhase::WaitingQuiet => 2,
        AgentAccessPhase::Updating => 3,
        AgentAccessPhase::Pausing => 4,
        AgentAccessPhase::Granting => 5,
        AgentAccessPhase::Reviving => 6,
        AgentAccessPhase::Notifying => 7,
        AgentAccessPhase::Succeeded => 8,
        AgentAccessPhase::Denied => 9,
        AgentAccessPhase::Failed => 10,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures phase_from_wire_rule(index, phase)))]
pub fn phase_from_wire_index(index: usize) -> Option<AgentAccessPhase> {
    match index {
        0 => Some(AgentAccessPhase::Pending),
        1 => Some(AgentAccessPhase::Connecting),
        2 => Some(AgentAccessPhase::WaitingQuiet),
        3 => Some(AgentAccessPhase::Updating),
        4 => Some(AgentAccessPhase::Pausing),
        5 => Some(AgentAccessPhase::Granting),
        6 => Some(AgentAccessPhase::Reviving),
        7 => Some(AgentAccessPhase::Notifying),
        8 => Some(AgentAccessPhase::Succeeded),
        9 => Some(AgentAccessPhase::Denied),
        10 => Some(AgentAccessPhase::Failed),
        _ => None,
    }
}

impl Serialize for AgentAccessPhase {
    // formal: core — Encode the exact stored phase tag. | Serde boundary | Serialize the corresponding variant of the wire enum. | agent_access_requests::phase_encoding::phase_wire_index
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WIRE_PHASES[phase_wire_index(*self)].serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AgentAccessPhase {
    // formal: core — Decode the exact stored phase tag. | Serde boundary | Keep Serde's enum and variant names and its unknown-variant error. | agent_access_requests::phase_encoding::phase_from_wire_index
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let encoding = PhaseEncoding::deserialize(deserializer)?;
        let phase = phase_from_wire_index(encoding as usize);
        phase.ok_or_else(|| serde::de::Error::custom("invalid AgentAccessPhase variant index"))
    }
}
