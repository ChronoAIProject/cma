//! Sequence custody of the legacy evidence record payloads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LegacyPosition {
    Message {
        sequence: u64,
        turn: u64,
        agent_role: bool,
    },
    Queued {
        sequence: u64,
        consumed_by: Option<u64>,
    },
    Approval {
        epoch: u64,
        request: Option<u64>,
        turn: Option<u64>,
    },
    Operation {
        origin: u64,
        sequence: u64,
    },
}

// Rule — Every event reference must be covered by the stored head; causal references follow their origins.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_evidence_position_rule(position, through, allowed)))]
pub fn position_allowed(position: LegacyPosition, through: u64) -> bool {
    match position {
        LegacyPosition::Message {
            sequence,
            turn,
            agent_role,
        } => {
            sequence > 0
                && sequence <= through
                && turn > 0
                && turn <= through
                && (!agent_role || sequence > turn)
        }
        LegacyPosition::Queued {
            sequence,
            consumed_by,
        } => {
            sequence > 0
                && sequence <= through
                && match consumed_by {
                    None => true,
                    Some(turn) => turn > sequence && turn <= through,
                }
        }
        LegacyPosition::Approval {
            epoch,
            request,
            turn,
        } => {
            epoch <= through
                && match request {
                    None => true,
                    Some(seq) => seq > epoch && seq <= through,
                }
                && match turn {
                    None => true,
                    Some(seq) => seq > 0 && seq <= through,
                }
        }
        LegacyPosition::Operation { origin, sequence } => {
            origin > 0 && origin <= through && sequence >= origin && sequence <= through
        }
    }
}
