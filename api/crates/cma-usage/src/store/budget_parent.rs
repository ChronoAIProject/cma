//! Read the retained model-budget turn and its certification.

use crate::budget::{stored_parent_rules::format_turn_key, TurnReservation};
use cma_types::{AgentId, SubjectId};
use serde::{Deserialize, Serialize};

mod certification;
mod parent_view;

pub use certification::{Certification, CertificationV1, CertificationV2};
pub use parent_view::read_canonical_parent;

pub const CERTIFICATION_FIELD: &str = "certification";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnRecord {
    pub owner: SubjectId,
    pub agent_id: AgentId,
    pub turn_sequence: Option<u64>,
    pub runtime_generation: Option<u64>,
    pub reservation: TurnReservation,
    /// The platform period this liability was charged to; absent for
    /// reservations made before a platform policy was enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_shard: Option<u16>,
    pub certification: Option<Certification>,
}

// formal: core — Supply the canonical Agent identifier directly to the verified turn-key formatter. | budget::stored_parent_rules::format_turn_key
pub fn turn_key(agent: &AgentId, turn: u64) -> String {
    format_turn_key(agent.as_str(), turn)
}
