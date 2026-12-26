use serde::{Deserialize, Serialize};

/// An explicit predecessor is a linear-history condition. It is independent
/// from optimistic resource revision checks and durable queue positions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentInputOrder {
    #[default]
    Append,
    AfterTurn {
        turn_sequence: Option<u64>,
    },
    /// A fresh reservation must establish this predecessor. Workers and old
    /// readers consume its existing AfterTurn dispatch fence.
    #[serde(rename = "after_turn", skip_deserializing)]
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
    pub fn dispatch_order(self) -> Self {
        match self {
            Self::AfterLatestTurn { turn_sequence } => Self::AfterTurn {
                turn_sequence: Some(turn_sequence),
            },
            order => order,
        }
    }
}
