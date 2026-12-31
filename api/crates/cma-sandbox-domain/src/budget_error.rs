use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_error_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetError {
    OwnerExhausted,
    TurnExhausted,
    Unavailable,
    InvalidPolicy,
    PlatformExhausted,
}

impl std::fmt::Display for BudgetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::OwnerExhausted => "owner budget is exhausted",
            Self::TurnExhausted => "turn budget is exhausted",
            Self::Unavailable => "budget usage is unavailable",
            Self::InvalidPolicy => "budget policy is invalid",
            Self::PlatformExhausted => "platform spend limit is reached",
        })
    }
}

impl std::error::Error for BudgetError {}

impl BudgetError {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_code_rule(self, result)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::OwnerExhausted => "owner_budget_exhausted",
            Self::TurnExhausted => "turn_budget_exhausted",
            Self::Unavailable | Self::InvalidPolicy => "budget_unavailable",
            Self::PlatformExhausted => "platform_budget_exhausted",
        }
    }

    pub const fn guidance(self) -> &'static str {
        match self {
            Self::OwnerExhausted => "HTTP 402: The owner's model budget is exhausted. After the budget is restored or its daily window resets, send a new message to continue. Completed work is preserved; this turn will not replay automatically.",
            Self::TurnExhausted => "HTTP 402: This turn reached its model budget. Send a new message with a smaller scope after budget is available. Completed work is preserved; this turn will not replay automatically.",
            Self::Unavailable | Self::InvalidPolicy => "HTTP 402: Model budget accounting is unavailable. After accounting is restored, send a new message to continue. Completed work is preserved; this turn will not replay automatically.",
            Self::PlatformExhausted => "The platform's spend limit for this period does not allow new work right now. Completed work is preserved. After the limit is raised, send a new message to continue; this turn will not replay automatically.",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "BudgetError", rename_all = "snake_case")]
enum BudgetErrorWire {
    OwnerExhausted,
    TurnExhausted,
    Unavailable,
    InvalidPolicy,
    PlatformExhausted,
}

impl Serialize for BudgetError {
    // Open proof — Prove the enum-to-wire tag map before Serde serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Self::OwnerExhausted => BudgetErrorWire::OwnerExhausted,
            Self::TurnExhausted => BudgetErrorWire::TurnExhausted,
            Self::Unavailable => BudgetErrorWire::Unavailable,
            Self::InvalidPolicy => BudgetErrorWire::InvalidPolicy,
            Self::PlatformExhausted => BudgetErrorWire::PlatformExhausted,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BudgetError {
    // Open proof — Prove the wire-to-enum tag map after Serde deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match BudgetErrorWire::deserialize(deserializer)? {
            BudgetErrorWire::OwnerExhausted => Self::OwnerExhausted,
            BudgetErrorWire::TurnExhausted => Self::TurnExhausted,
            BudgetErrorWire::Unavailable => Self::Unavailable,
            BudgetErrorWire::InvalidPolicy => Self::InvalidPolicy,
            BudgetErrorWire::PlatformExhausted => Self::PlatformExhausted,
        })
    }
}
