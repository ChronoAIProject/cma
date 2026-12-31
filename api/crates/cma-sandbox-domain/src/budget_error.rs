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
    // formal: core — Write the public message of the refusal. | budget_error::BudgetError::message
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for BudgetError {}

impl BudgetError {
    // Rule — Each budget refusal has its own public message.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_message_rule(self, result)))]
    pub const fn message(self) -> &'static str {
        match self {
            Self::OwnerExhausted => "owner budget is exhausted",
            Self::TurnExhausted => "turn budget is exhausted",
            Self::Unavailable => "budget usage is unavailable",
            Self::InvalidPolicy => "budget policy is invalid",
            Self::PlatformExhausted => "platform spend limit is reached",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_code_rule(self, result)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::OwnerExhausted => "owner_budget_exhausted",
            Self::TurnExhausted => "turn_budget_exhausted",
            Self::Unavailable | Self::InvalidPolicy => "budget_unavailable",
            Self::PlatformExhausted => "platform_budget_exhausted",
        }
    }

    // Rule — The guidance names the budget that refused the work and when a new message can continue it.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_guidance_rule(self, result)))]
    pub const fn guidance(self) -> &'static str {
        match self {
            Self::OwnerExhausted => "HTTP 402: The owner's model budget is exhausted. After the budget is restored or its daily window resets, send a new message to continue. Completed work is preserved; this turn will not replay automatically.",
            Self::TurnExhausted => "HTTP 402: This turn reached its model budget. Send a new message with a smaller scope after budget is available. Completed work is preserved; this turn will not replay automatically.",
            Self::Unavailable | Self::InvalidPolicy => "HTTP 402: Model budget accounting is unavailable. After accounting is restored, send a new message to continue. Completed work is preserved; this turn will not replay automatically.",
            Self::PlatformExhausted => "The platform's spend limit for this period does not allow new work right now. Completed work is preserved. After the limit is raised, send a new message to continue; this turn will not replay automatically.",
        }
    }
}

/// Reads the stored forms. Its variants stand in the order of `BudgetError`.
#[derive(Deserialize)]
#[serde(rename = "BudgetError", rename_all = "snake_case")]
enum BudgetErrorWire {
    OwnerExhausted,
    TurnExhausted,
    Unavailable,
    InvalidPolicy,
    PlatformExhausted,
}

impl Serialize for BudgetError {
    // formal: core — Write the tag of the refusal with its place in the order. | budget_error::budget_error_form
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (place, tag) = budget_error_form(*self);
        serializer.serialize_unit_variant("BudgetError", place, tag)
    }
}

impl<'de> Deserialize<'de> for BudgetError {
    // formal: core — Give the refusal at the place that the stored form names. | budget_error::stored_budget_error
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = budget_error_place(deserializer)?;
        stored_budget_error(place)
            .ok_or_else(|| serde::de::Error::custom("unknown budget refusal place"))
    }
}

// formal: blocked — Read a stored tag or place and give its place in the order of the private enum. | Serde | The derived reader decides the accepted forms and words every refusal. | budget_error_boundary::stored_budget_errors_are_unchanged
fn budget_error_place<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    BudgetErrorWire::deserialize(deserializer).map(|stored| stored as u32)
}

// Rule — Each budget refusal is stored with its own place and tag.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures budget_error_form_rule(error, form)))]
pub const fn budget_error_form(error: BudgetError) -> (u32, &'static str) {
    match error {
        BudgetError::OwnerExhausted => (0, "owner_exhausted"),
        BudgetError::TurnExhausted => (1, "turn_exhausted"),
        BudgetError::Unavailable => (2, "unavailable"),
        BudgetError::InvalidPolicy => (3, "invalid_policy"),
        BudgetError::PlatformExhausted => (4, "platform_exhausted"),
    }
}

// Rule — Each stored place gives back its own budget refusal, and no other place gives one.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures stored_budget_error_rule(place, error)))]
pub const fn stored_budget_error(place: u32) -> Option<BudgetError> {
    match place {
        0 => Some(BudgetError::OwnerExhausted),
        1 => Some(BudgetError::TurnExhausted),
        2 => Some(BudgetError::Unavailable),
        3 => Some(BudgetError::InvalidPolicy),
        4 => Some(BudgetError::PlatformExhausted),
        _ => None,
    }
}
