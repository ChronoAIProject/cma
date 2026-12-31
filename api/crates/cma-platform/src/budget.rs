//! Model budget settings and accounting units supplied by operators.

use cma_kit_mongo::integer::{signed_value, unsigned_value};

use crate::{
    rules::{budget_day_offset, budget_reset_plan, BudgetResetAction},
    SubjectId,
};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget/policy_spec.rs");

#[doc(hidden)]
pub mod platform;
#[doc(hidden)]
pub mod request_model;
mod timezone;
mod wire;
pub use platform::{CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels};
pub use request_model::{ModelRequest, RequestModelPolicy};
pub use timezone::owner_day_timezones;
use values::policy_values_valid;

/// Exact accounting units. Their valuation is configured privately by an operator.
/// There is deliberately no built-in price, allowance or currency conversion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetPolicy {
    pub owner_day_limit: u64,
    pub turn_limit: u64,
    pub max_calls_per_turn: u64,
    pub day_timezone: String,
    pub input_token_units: u64,
    pub output_token_units: u64,
    pub max_unobserved_units: u64,
    pub usage_timeout_seconds: u64,
}

impl BudgetPolicy {
    // formal: core — Check the proved limits before resolving the configured timezone. | budget::BudgetPolicy::validate_limits, rules::budget_timezone_name_allowed
    pub fn validate(&self) -> Result<(), BudgetError> {
        self.validate_limits()?;
        timezone::resolve(&self.day_timezone).ok_or(BudgetError::InvalidPolicy)?;
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_limits_rule(self, result)))]
    pub fn validate_limits(&self) -> Result<(), BudgetError> {
        if policy_values_valid(self) {
            Ok(())
        } else {
            Err(BudgetError::InvalidPolicy)
        }
    }

    // formal: core — Convert the local date and epoch to Julian days for the accounting day rule. | rules::budget_day_offset
    pub fn day(&self, now: u64) -> Result<u64, BudgetError> {
        let date = self.zoned(now)?.date();
        let month =
            time::Month::try_from(date.month() as u8).map_err(|_| BudgetError::Unavailable)?;
        let date = time::Date::from_calendar_date(i32::from(date.year()), month, date.day() as u8)
            .map_err(|_| BudgetError::Unavailable)?;
        let epoch = time::Date::from_calendar_date(1970, time::Month::January, 1)
            .map_err(|_| BudgetError::Unavailable)?;
        budget_day_offset(date.to_julian_day(), epoch.to_julian_day()).ok_or(BudgetError::Unavailable)
    }

    /// The start of the next accounting day, as seconds since the Unix epoch.
    // formal: core — Apply the reset plan to Jiff's exact midnight timestamp and offset kind. | rules::budget_reset_plan, cma_kit_mongo::integer::unsigned_value
    pub fn next_reset_at(&self, now: u64) -> Result<u64, BudgetError> {
        let current = self.zoned(now)?;
        let zone = current.time_zone();
        let tomorrow = current
            .date()
            .tomorrow()
            .map_err(|_| BudgetError::Unavailable)?;
        let midnight = zone.to_ambiguous_timestamp(tomorrow.at(0, 0, 0, 0));
        let gap = matches!(midnight.offset(), jiff::tz::AmbiguousOffset::Gap { .. });
        let earlier = midnight.earlier().map_err(|_| BudgetError::Unavailable)?;
        let reset = match budget_reset_plan(gap, earlier) {
            BudgetResetAction::At(timestamp) => timestamp,
            // The clock can jump across midnight. The day starts at the transition.
            BudgetResetAction::ReadTransition(timestamp) => zone
                .following(timestamp)
                .next()
                .ok_or(BudgetError::Unavailable)?
                .timestamp(),
        };
        unsigned_value(reset.as_second()).ok_or(BudgetError::Unavailable)
    }

    // formal: core — Resolve the configured timezone, then pass checked signed seconds to Jiff. | rules::budget_timezone_name_allowed, cma_kit_mongo::integer::signed_value
    fn zoned(&self, now: u64) -> Result<jiff::Zoned, BudgetError> {
        let zone = timezone::resolve(&self.day_timezone).ok_or(BudgetError::Unavailable)?;
        Ok(
            jiff::Timestamp::from_second(signed_value(now).ok_or(BudgetError::Unavailable)?)
                .map_err(|_| BudgetError::Unavailable)?
                .to_zoned(zone),
        )
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures value_usage_rule(self, input, output, result)))]
    pub fn value_usage(&self, input: u64, output: u64) -> Result<u64, BudgetError> {
        let input_units = input
            .checked_mul(self.input_token_units)
            .ok_or(BudgetError::Unavailable)?;
        let output_units = output
            .checked_mul(self.output_token_units)
            .ok_or(BudgetError::Unavailable)?;
        let valued = input_units
            .checked_add(output_units)
            .ok_or(BudgetError::Unavailable)?;
        if valued > i64::MAX as u64 {
            return Err(BudgetError::Unavailable);
        }
        Ok(valued)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures headroom_rule(self, observed, result)))]
    pub fn require_turn_headroom(&self, observed: u64) -> Result<(), BudgetError> {
        match observed.checked_add(self.max_unobserved_units) {
            Some(liability) if liability < self.turn_limit => Ok(()),
            _ => Err(BudgetError::TurnExhausted),
        }
    }
}

#[doc(hidden)]
pub mod values {
    use super::BudgetError;
    use super::BudgetPolicy;
    #[cfg(verus_keep_ghost)]
    include!("budget/values_spec.rs");
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;

    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub struct BudgetPolicyWireFields<T> {
        pub owner_day_limit: u64,
        pub turn_limit: u64,
        pub max_calls_per_turn: u64,
        pub day_timezone: T,
        pub input_token_units: u64,
        pub output_token_units: u64,
        pub max_unobserved_units: u64,
        pub usage_timeout_seconds: u64,
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_budget_wire_fields_rule(policy, &result)))]
    pub fn owner_budget_wire_fields(policy: &BudgetPolicy) -> BudgetPolicyWireFields<&str> {
        BudgetPolicyWireFields {
            owner_day_limit: policy.owner_day_limit,
            turn_limit: policy.turn_limit,
            max_calls_per_turn: policy.max_calls_per_turn,
            day_timezone: policy.day_timezone.as_str(),
            input_token_units: policy.input_token_units,
            output_token_units: policy.output_token_units,
            max_unobserved_units: policy.max_unobserved_units,
            usage_timeout_seconds: policy.usage_timeout_seconds,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_budget_from_wire_fields_rule(&fields, &result)))]
    pub fn owner_budget_from_wire_fields(fields: BudgetPolicyWireFields<String>) -> BudgetPolicy {
        BudgetPolicy {
            owner_day_limit: fields.owner_day_limit,
            turn_limit: fields.turn_limit,
            max_calls_per_turn: fields.max_calls_per_turn,
            day_timezone: fields.day_timezone,
            input_token_units: fields.input_token_units,
            output_token_units: fields.output_token_units,
            max_unobserved_units: fields.max_unobserved_units,
            usage_timeout_seconds: fields.usage_timeout_seconds,
        }
    }

    /// The largest accounting unit value a JSON client can represent exactly.
    #[cfg_attr(verus_keep_ghost, verus_verify)]
    const MAX_EXACT_POLICY_UNITS: u64 = 9_007_199_254_740_991;

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_values_rule(policy, result)))]
    pub fn policy_values_valid(policy: &BudgetPolicy) -> bool {
        policy.owner_day_limit <= MAX_EXACT_POLICY_UNITS
            && policy.turn_limit <= policy.owner_day_limit
            && policy.max_unobserved_units < policy.turn_limit
            && policy.max_unobserved_units != 0
            && policy.input_token_units != 0
            && policy.input_token_units <= MAX_EXACT_POLICY_UNITS
            && policy.output_token_units != 0
            && policy.output_token_units <= MAX_EXACT_POLICY_UNITS
            && policy.usage_timeout_seconds >= 1
            && policy.usage_timeout_seconds <= 300
            && policy.max_calls_per_turn != 0
            && policy.max_calls_per_turn <= u64::from(u32::MAX)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_budget_rule(enabled, selected, default, result)))]
    pub fn select_owner_budget<'a>(
        enabled: bool,
        selected: Option<&'a BudgetPolicy>,
        default: Option<&'a BudgetPolicy>,
    ) -> Option<&'a BudgetPolicy> {
        match (enabled, selected) {
            (false, _) => None,
            (true, Some(policy)) => Some(policy),
            (true, None) => default,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_model_policy_rule(model_bytes, trimmed, overhead, result)))]
    pub fn validate_request_model_policy(
        model_bytes: usize,
        trimmed: bool,
        overhead: u64,
    ) -> Result<(), BudgetError> {
        if model_bytes == 0
            || model_bytes > 128
            || !trimmed
            || overhead == 0
            || overhead > 1_048_576
        {
            return Err(BudgetError::InvalidPolicy);
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures omit_budget_rule(enabled, has_platform, has_default, has_owners, has_requests, result)))]
    pub fn omit_budget_settings(
        enabled: bool,
        has_platform: bool,
        has_default: bool,
        has_owners: bool,
        has_requests: bool,
    ) -> bool {
        !(enabled || has_platform || has_default || has_owners || has_requests)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures request_quote_rule(policy, overhead, model_matches, input_bytes, output_tokens, fingerprint@, result),
    ))]
    pub fn quote_request(
        policy: &BudgetPolicy,
        overhead: u64,
        model_matches: bool,
        input_bytes: u64,
        output_tokens: u64,
        fingerprint: &[u8],
    ) -> Result<u64, BudgetError> {
        if !model_matches
            || input_bytes == 0
            || input_bytes > 32 * 1024
            || output_tokens == 0
            || output_tokens > 4096
            || !super::request_model::valid_fingerprint(fingerprint)
        {
            return Err(BudgetError::Unavailable);
        }
        let input = input_bytes
            .checked_add(overhead)
            .ok_or(BudgetError::Unavailable)?;
        policy.value_usage(input, output_tokens)
    }
}

/// Explicit owner scope supports isolated production verification. An absent
/// policy leaves the existing admission contract in force during rollout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<PlatformBudgetPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_policy: Option<BudgetPolicy>,
    pub owners: Vec<OwnerBudgetPolicy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_models: Vec<RequestModelPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerBudgetPolicy {
    pub owner: SubjectId,
    pub policy: BudgetPolicy,
}

impl BudgetSettings {
    /// Only this empty shape can be omitted for strict pre-budget readers.
    /// Disabled policies with retained values still require compatible readers.
    // formal: core — Borrow presence and emptiness from the original settings fields. | budget::values::omit_budget_settings
    pub fn is_empty_disabled(&self) -> bool {
        values::omit_budget_settings(
            self.enabled,
            self.platform.is_some(),
            self.default_policy.is_some(),
            !self.owners.is_empty(),
            !self.request_models.is_empty(),
        )
    }

    // formal: core — Apply the collection gates and policy validations to the original settings in order. | rules::budget_policy_entry_allowed, rules::budget_has_required_policies, rules::budget_model_count_allowed, rules::budget_owner_count_allowed
    pub fn validate(&self) -> Result<(), BudgetError> {
        use crate::rules::{
            budget_has_required_policies, budget_model_count_allowed, budget_owner_count_allowed,
            budget_policy_entry_allowed, BudgetPolicyEntry,
        };
        if !budget_model_count_allowed(self.request_models.len()) {
            return Err(BudgetError::InvalidPolicy);
        }
        let mut models = Vec::with_capacity(self.request_models.len());
        for model in &self.request_models {
            model.validate()?;
            let name = model.model.as_str();
            if !budget_policy_entry_allowed(BudgetPolicyEntry::Model, &models, name) {
                return Err(BudgetError::InvalidPolicy);
            }
            models.push(name);
        }
        if let Some(platform) = &self.platform {
            platform.validate()?;
        }
        if !budget_has_required_policies(
            self.enabled,
            self.platform.is_some(),
            self.default_policy.is_some(),
            self.owners.len(),
        ) {
            return Err(BudgetError::InvalidPolicy);
        }
        if let Some(policy) = &self.default_policy {
            policy.validate()?;
        }
        if !budget_owner_count_allowed(self.owners.len()) {
            return Err(BudgetError::InvalidPolicy);
        }
        let mut owners = Vec::with_capacity(self.owners.len());
        for entry in &self.owners {
            let owner = entry.owner.as_str();
            if !budget_policy_entry_allowed(BudgetPolicyEntry::Owner, &owners, owner) {
                return Err(BudgetError::InvalidPolicy);
            }
            owners.push(owner);
            entry.policy.validate()?;
        }
        Ok(())
    }

    // formal: core — Index the original policy roster with the first exact owner match, then apply the proved default or disable decision. | rules::configured_owner_index, budget::values::select_owner_budget
    pub fn for_owner(&self, owner: &SubjectId) -> Option<&BudgetPolicy> {
        let selected = if self.enabled {
            let owners = self
                .owners
                .iter()
                .map(|entry| entry.owner.as_str())
                .collect::<Vec<_>>();
            crate::rules::configured_owner_index(&owners, owner.as_str())
                .map(|index| &self.owners[index].policy)
        } else {
            None
        };
        values::select_owner_budget(self.enabled, selected, self.default_policy.as_ref())
    }
}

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
