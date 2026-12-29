//! Stored budget shape and projections for the verified policy values.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{BudgetError, BudgetPolicy, CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels};

#[derive(Serialize, Deserialize)]
#[serde(rename = "BudgetPolicy", deny_unknown_fields)]
struct BudgetPolicyWire<'a> {
    owner_day_limit: u64,
    turn_limit: u64,
    max_calls_per_turn: u64,
    day_timezone: Cow<'a, str>,
    input_token_units: u64,
    output_token_units: u64,
    max_unobserved_units: u64,
    usage_timeout_seconds: u64,
}

impl Serialize for BudgetPolicy {
    // formal: blocked — Carry each stored field through the Serde serializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        BudgetPolicyWire {
            owner_day_limit: self.owner_day_limit,
            turn_limit: self.turn_limit,
            max_calls_per_turn: self.max_calls_per_turn,
            day_timezone: Cow::Borrowed(&self.day_timezone),
            input_token_units: self.input_token_units,
            output_token_units: self.output_token_units,
            max_unobserved_units: self.max_unobserved_units,
            usage_timeout_seconds: self.usage_timeout_seconds,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BudgetPolicy {
    // formal: blocked — Read the exact stored fields through the Serde deserializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = BudgetPolicyWire::deserialize(deserializer)?;
        Ok(Self {
            owner_day_limit: wire.owner_day_limit,
            turn_limit: wire.turn_limit,
            max_calls_per_turn: wire.max_calls_per_turn,
            day_timezone: wire.day_timezone.into_owned(),
            input_token_units: wire.input_token_units,
            output_token_units: wire.output_token_units,
            max_unobserved_units: wire.max_unobserved_units,
            usage_timeout_seconds: wire.usage_timeout_seconds,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "PlatformBudgetPolicy", deny_unknown_fields)]
struct PlatformBudgetPolicyWire<'a> {
    period_cap: u64,
    period_start: Cow<'a, str>,
    period_end: Cow<'a, str>,
    warning_percent: u8,
    stop_percent: u8,
    protected_reserve: u64,
    lag_allowance: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cloud: Option<CloudSpendPolicy>,
}

impl Serialize for PlatformBudgetPolicy {
    // formal: blocked — Carry each stored field through the Serde serializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PlatformBudgetPolicyWire {
            period_cap: self.period_cap,
            period_start: Cow::Borrowed(&self.period_start),
            period_end: Cow::Borrowed(&self.period_end),
            warning_percent: self.warning_percent,
            stop_percent: self.stop_percent,
            protected_reserve: self.protected_reserve,
            lag_allowance: self.lag_allowance,
            cloud: self.cloud.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PlatformBudgetPolicy {
    // formal: blocked — Read the exact stored fields through the Serde deserializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PlatformBudgetPolicyWire::deserialize(deserializer)?;
        Ok(Self {
            period_cap: wire.period_cap,
            period_start: wire.period_start.into_owned(),
            period_end: wire.period_end.into_owned(),
            warning_percent: wire.warning_percent,
            stop_percent: wire.stop_percent,
            protected_reserve: wire.protected_reserve,
            lag_allowance: wire.lag_allowance,
            cloud: wire.cloud,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "CloudSpendPolicy", deny_unknown_fields)]
struct CloudSpendPolicyWire {
    run_rate_units_per_day: u64,
    max_observation_age_seconds: u64,
}

impl Serialize for CloudSpendPolicy {
    // formal: blocked — Carry each stored field through the Serde serializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        CloudSpendPolicyWire {
            run_rate_units_per_day: self.run_rate_units_per_day,
            max_observation_age_seconds: self.max_observation_age_seconds,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CloudSpendPolicy {
    // formal: blocked — Read the exact stored fields through the Serde deserializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = CloudSpendPolicyWire::deserialize(deserializer)?;
        Ok(Self {
            run_rate_units_per_day: wire.run_rate_units_per_day,
            max_observation_age_seconds: wire.max_observation_age_seconds,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "SpendLevels")]
struct SpendLevelsWire {
    warning: u64,
    stop: u64,
    disposable: u64,
}

impl Serialize for SpendLevels {
    // formal: blocked — Carry each stored field through the Serde serializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SpendLevelsWire {
            warning: self.warning,
            stop: self.stop,
            disposable: self.disposable,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SpendLevels {
    // formal: blocked — Read the exact stored fields through the Serde deserializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = SpendLevelsWire::deserialize(deserializer)?;
        Ok(Self {
            warning: wire.warning,
            stop: wire.stop,
            disposable: wire.disposable,
        })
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
    // formal: blocked — Carry each stored field through the Serde serializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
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
    // formal: blocked — Read the exact stored fields through the Serde deserializer. | budget_policy_wire_fields_keep_their_names_order_and_optionality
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
