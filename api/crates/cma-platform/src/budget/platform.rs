use super::BudgetError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("platform_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAXIMUM: u64 = 9_007_199_254_740_991;

/// Explicit reporting interval and privately supplied platform stop policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformBudgetPolicy {
    pub period_cap: u64,
    pub period_start: String,
    pub period_end: String,
    pub warning_percent: u8,
    pub stop_percent: u8,
    pub protected_reserve: u64,
    pub lag_allowance: u64,
    /// Absent means platform spend metering is not enabled (decision 31): no
    /// period row, closure or platform check applies. Once present, a missing
    /// or stale observation is metering-unavailable, never a zero figure.
    pub cloud: Option<CloudSpendPolicy>,
}

/// Operator-configured projection of the cloud bill between observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudSpendPolicy {
    pub run_rate_units_per_day: u64,
    pub max_observation_age_seconds: u64,
}

impl CloudSpendPolicy {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_policy_rule(self, result)))]
    pub fn validate(&self) -> Result<(), BudgetError> {
        if self.run_rate_units_per_day == 0
            || self.run_rate_units_per_day > MAXIMUM
            || self.max_observation_age_seconds == 0
            || self.max_observation_age_seconds > MAXIMUM
        {
            return Err(BudgetError::InvalidPolicy);
        }
        Ok(())
    }
}

/// Levels derived from one settings revision, in private accounting units.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpendLevels {
    pub warning: u64,
    pub stop: u64,
    pub disposable: u64,
}

impl PlatformBudgetPolicy {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_valid_rule(self, result)))]
    pub fn validate(&self) -> Result<(), BudgetError> {
        validate_platform_values(self)?;
        if let Some(cloud) = &self.cloud {
            cloud.validate()?;
        }
        self.period_bounds()?;
        self.levels()?;
        Ok(())
    }

    /// `disposable = stop − protected_reserve − lag_allowance`, which must be positive.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_levels_rule(self, result)))]
    pub fn levels(&self) -> Result<SpendLevels, BudgetError> {
        let (warning, stop, disposable) = crate::rules::spend_levels(
            self.period_cap,
            self.warning_percent,
            self.stop_percent,
            self.protected_reserve,
            self.lag_allowance,
        )
        .ok_or(BudgetError::InvalidPolicy)?;
        Ok(SpendLevels {
            warning,
            stop,
            disposable,
        })
    }

    /// The period as `(start, end)` seconds; the row is keyed by its start.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_period_bounds_rule(self, result)))]
    pub fn period_bounds(&self) -> Result<(u64, u64), BudgetError> {
        let start =
            crate::seconds_from_rfc3339(&self.period_start).ok_or(BudgetError::InvalidPolicy)?;
        let end = crate::seconds_from_rfc3339(&self.period_end);
        crate::rules::period(Some(start), end).ok_or(BudgetError::InvalidPolicy)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_values_rule(policy, result)))]
pub fn validate_platform_values(policy: &PlatformBudgetPolicy) -> Result<(), BudgetError> {
    if policy.period_cap == 0
        || policy.period_cap > MAXIMUM
        || policy.protected_reserve > MAXIMUM
        || policy.lag_allowance > MAXIMUM
        || policy.warning_percent == 0
        || policy.warning_percent >= policy.stop_percent
        || policy.stop_percent > 100
    {
        return Err(BudgetError::InvalidPolicy);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_wire_fields_rule(policy, result)))]
pub fn cloud_wire_fields(policy: &CloudSpendPolicy) -> (u64, u64) {
    (
        policy.run_rate_units_per_day,
        policy.max_observation_age_seconds,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_from_wire_fields_rule(run_rate_units_per_day, max_observation_age_seconds, &result)))]
pub fn cloud_from_wire_fields(
    run_rate_units_per_day: u64,
    max_observation_age_seconds: u64,
) -> CloudSpendPolicy {
    CloudSpendPolicy {
        run_rate_units_per_day,
        max_observation_age_seconds,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures levels_wire_fields_rule(levels, result)))]
pub fn levels_wire_fields(levels: &SpendLevels) -> (u64, u64, u64) {
    (levels.warning, levels.stop, levels.disposable)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures levels_from_wire_fields_rule(warning, stop, disposable, &result)))]
pub fn levels_from_wire_fields(warning: u64, stop: u64, disposable: u64) -> SpendLevels {
    SpendLevels {
        warning,
        stop,
        disposable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PlatformBudgetWireFields<S, C> {
    pub period_cap: u64,
    pub period_start: S,
    pub period_end: S,
    pub warning_percent: u8,
    pub stop_percent: u8,
    pub protected_reserve: u64,
    pub lag_allowance: u64,
    pub cloud: C,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_budget_wire_fields_rule(policy, &result)))]
pub fn platform_budget_wire_fields(
    policy: &PlatformBudgetPolicy,
) -> PlatformBudgetWireFields<&str, &Option<CloudSpendPolicy>> {
    PlatformBudgetWireFields {
        period_cap: policy.period_cap,
        period_start: policy.period_start.as_str(),
        period_end: policy.period_end.as_str(),
        warning_percent: policy.warning_percent,
        stop_percent: policy.stop_percent,
        protected_reserve: policy.protected_reserve,
        lag_allowance: policy.lag_allowance,
        cloud: &policy.cloud,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_budget_from_wire_fields_rule(&fields, &result)))]
pub fn platform_budget_from_wire_fields(
    fields: PlatformBudgetWireFields<String, Option<CloudSpendPolicy>>,
) -> PlatformBudgetPolicy {
    PlatformBudgetPolicy {
        period_cap: fields.period_cap,
        period_start: fields.period_start,
        period_end: fields.period_end,
        warning_percent: fields.warning_percent,
        stop_percent: fields.stop_percent,
        protected_reserve: fields.protected_reserve,
        lag_allowance: fields.lag_allowance,
        cloud: fields.cloud,
    }
}
