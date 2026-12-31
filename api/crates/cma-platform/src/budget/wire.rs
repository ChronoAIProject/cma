//! Stored budget shape and projections for the verified policy values.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::values::{
    owner_budget_from_wire_fields, owner_budget_wire_fields, BudgetPolicyWireFields,
};

use super::{
    platform::{
        cloud_from_wire_fields, cloud_wire_fields, levels_from_wire_fields, levels_wire_fields,
        platform_budget_from_wire_fields, platform_budget_wire_fields, PlatformBudgetWireFields,
    },
    BudgetError, BudgetPolicy, CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels,
};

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
    // formal: core — Serialize precisely the proved owner budget fields. | budget::values::owner_budget_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = owner_budget_wire_fields(self);
        BudgetPolicyWire {
            owner_day_limit: fields.owner_day_limit,
            turn_limit: fields.turn_limit,
            max_calls_per_turn: fields.max_calls_per_turn,
            day_timezone: Cow::Borrowed(fields.day_timezone),
            input_token_units: fields.input_token_units,
            output_token_units: fields.output_token_units,
            max_unobserved_units: fields.max_unobserved_units,
            usage_timeout_seconds: fields.usage_timeout_seconds,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BudgetPolicy {
    // formal: core — Apply the owner budget field rule to the original Serde record. | budget::values::owner_budget_from_wire_fields
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = BudgetPolicyWire::deserialize(deserializer)?;
        Ok(owner_budget_from_wire_fields(BudgetPolicyWireFields {
            owner_day_limit: wire.owner_day_limit,
            turn_limit: wire.turn_limit,
            max_calls_per_turn: wire.max_calls_per_turn,
            day_timezone: wire.day_timezone.into_owned(),
            input_token_units: wire.input_token_units,
            output_token_units: wire.output_token_units,
            max_unobserved_units: wire.max_unobserved_units,
            usage_timeout_seconds: wire.usage_timeout_seconds,
        }))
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
    // formal: core — Pass the proved platform budget fields to the original Serde writer. | budget::platform::platform_budget_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = platform_budget_wire_fields(self);
        PlatformBudgetPolicyWire {
            period_cap: fields.period_cap,
            period_start: Cow::Borrowed(fields.period_start),
            period_end: Cow::Borrowed(fields.period_end),
            warning_percent: fields.warning_percent,
            stop_percent: fields.stop_percent,
            protected_reserve: fields.protected_reserve,
            lag_allowance: fields.lag_allowance,
            cloud: fields.cloud.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PlatformBudgetPolicy {
    // formal: core — Reconstruct the platform budget from the original Serde reader's fields. | budget::platform::platform_budget_from_wire_fields
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PlatformBudgetPolicyWire::deserialize(deserializer)?;
        Ok(platform_budget_from_wire_fields(PlatformBudgetWireFields {
            period_cap: wire.period_cap,
            period_start: wire.period_start.into_owned(),
            period_end: wire.period_end.into_owned(),
            warning_percent: wire.warning_percent,
            stop_percent: wire.stop_percent,
            protected_reserve: wire.protected_reserve,
            lag_allowance: wire.lag_allowance,
            cloud: wire.cloud,
        }))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "CloudSpendPolicy", deny_unknown_fields)]
struct CloudSpendPolicyWire {
    run_rate_units_per_day: u64,
    max_observation_age_seconds: u64,
}

impl Serialize for CloudSpendPolicy {
    // formal: core — Pass the proved cloud fields to the original Serde writer. | budget::platform::cloud_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (run_rate_units_per_day, max_observation_age_seconds) = cloud_wire_fields(self);
        CloudSpendPolicyWire {
            run_rate_units_per_day,
            max_observation_age_seconds,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CloudSpendPolicy {
    // formal: core — Reconstruct the cloud policy from the original Serde reader's fields. | budget::platform::cloud_from_wire_fields
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = CloudSpendPolicyWire::deserialize(deserializer)?;
        Ok(cloud_from_wire_fields(
            wire.run_rate_units_per_day,
            wire.max_observation_age_seconds,
        ))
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
    // formal: core — Pass the proved spend levels to the original Serde writer. | budget::platform::levels_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (warning, stop, disposable) = levels_wire_fields(self);
        SpendLevelsWire {
            warning,
            stop,
            disposable,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SpendLevels {
    // formal: core — Reconstruct spend levels from the original Serde reader's fields. | budget::platform::levels_from_wire_fields
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = SpendLevelsWire::deserialize(deserializer)?;
        Ok(levels_from_wire_fields(
            wire.warning,
            wire.stop,
            wire.disposable,
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename = "BudgetError", rename_all = "snake_case")]
#[repr(u32)]
enum BudgetErrorWire {
    OwnerExhausted = 0,
    TurnExhausted = 1,
    Unavailable = 2,
    InvalidPolicy = 3,
    PlatformExhausted = 4,
}

impl Serialize for BudgetError {
    // formal: core — Write the original Serde unit variant from its proved name and ordinal. | rules::budget_error_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name) = crate::rules::budget_error_wire_fields(*self);
        serializer.serialize_unit_variant("BudgetError", index, name)
    }
}

impl<'de> Deserialize<'de> for BudgetError {
    // formal: core — Apply the proved variant map to the ordinal of the original Serde result. | rules::budget_error_from_wire_index
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = BudgetErrorWire::deserialize(deserializer)?;
        crate::rules::budget_error_from_wire_index(wire as u32)
            .ok_or_else(|| serde::de::Error::custom("unknown budget error variant"))
    }
}
