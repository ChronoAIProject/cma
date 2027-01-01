#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_spec.rs");

use serde::{Deserialize, Serialize};

/// An explicit predecessor is a linear-history condition. It is independent
/// from optimistic resource revision checks and durable queue positions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentInputOrder {
    #[default]
    Append,
    AfterTurn {
        turn_sequence: Option<u64>,
    },
    /// A fresh reservation must establish this predecessor. Workers and old
    /// readers consume its existing AfterTurn dispatch fence.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(rename = "after_turn", skip_deserializing)
    )]
    AfterLatestTurn {
        turn_sequence: u64,
    },
    /// Reserved atomically with cancellation of this turn. These messages
    /// precede ordinary queued input without changing its admission order.
    InterruptAfterTurn {
        turn_sequence: u64,
    },
}

impl AgentInputOrder {
    // Rule — Convert the latest-turn predecessor to an explicit dispatch predecessor with the same sequence and preserve every other order.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures dispatch_fence(self, r)))]
    pub fn dispatch_order(self) -> Self {
        match self {
            Self::AfterLatestTurn { turn_sequence } => Self::AfterTurn {
                turn_sequence: Some(turn_sequence),
            },
            order => order,
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentInputOrder { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentInputOrder { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
