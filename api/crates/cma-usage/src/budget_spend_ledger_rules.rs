use crate::budget::{
    CloudObservation, OperatorAdmissionState, PlatformAdmissionState, PlatformPeriodLedger,
    PlatformSpendState, SpendLevels,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_spend_ledger_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CloudObservationWrite {
    Insert,
    Replay,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures cloud_observation_input_rule(observed_through, now, units, allowed)
))]
pub fn cloud_observation_input(observed_through: u64, now: u64, units: u64) -> bool {
    // Preserve the existing 2^53 - 1 limit for operator input.
    observed_through <= now && units <= 9_007_199_254_740_991
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures cloud_observation_period_rule(observed_through, start, end, allowed)
))]
pub fn cloud_observation_period(observed_through: u64, start: u64, end: u64) -> bool {
    start <= observed_through && observed_through <= end
}

#[cfg_attr(verus_keep_ghost, verus_spec(write =>
    ensures cloud_observation_write_rule(retained_units, proposed_units, write)
))]
pub fn cloud_observation_write(
    retained_units: Option<u64>,
    proposed_units: u64,
) -> CloudObservationWrite {
    match retained_units {
        None => CloudObservationWrite::Insert,
        Some(units) if units == proposed_units => CloudObservationWrite::Replay,
        Some(_) => CloudObservationWrite::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures budget_spend_policy_rule(read, selected)))]
pub fn budget_spend_policy<P>(read: Option<(Option<P>, u64)>) -> (Option<P>, u64) {
    match read {
        Some(value) => value,
        None => (None, 0),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(state =>
    ensures budget_spend_admission_state_rule(admission, operator, &state)
))]
pub fn budget_spend_admission_state(
    admission: Option<PlatformAdmissionState>,
    operator: OperatorAdmissionState,
) -> PlatformAdmissionState {
    let (configured, closures) = match admission {
        Some(state) => (state.configured, state.closures),
        None => (false, Vec::new()),
    };
    PlatformAdmissionState {
        configured,
        closures,
        operator_control: operator,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetSpendEvidence {
    pub levels: Option<SpendLevels>,
    pub committed: Option<u64>,
    pub ledger: Option<PlatformPeriodLedger>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(state =>
    ensures budget_spend_read_state_rule(revision, evidence, &state)
))]
pub fn budget_spend_read_state(
    revision: u64, evidence: Option<BudgetSpendEvidence>,
) -> PlatformSpendState {
    let (metering_enabled, levels, committed, ledger) = match evidence {
        Some(evidence) => (true, evidence.levels, evidence.committed, evidence.ledger),
        None => (false, None, None, None),
    };
    PlatformSpendState {
        metering_enabled,
        settings_revision: revision,
        levels,
        committed,
        ledger,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(record =>
    ensures cloud_observation_record_rule(observed_through, units, now, revision, &record)
))]
pub fn cloud_observation_record(
    observed_through: u64,
    units: u64,
    now: u64,
    revision: u64,
) -> CloudObservation {
    CloudObservation {
        observed_through,
        units,
        recorded_at: now,
        settings_revision: revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(decoded =>
    ensures budget_spend_settings_decode_rule(read, decoded)
))]
pub fn budget_spend_settings_decode<T, E>(read: Option<Result<T, E>>) -> Result<Option<T>, E> {
    match read {
        None => Ok(None),
        Some(Ok(value)) => Ok(Some(value)),
        Some(Err(error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures cloud_observation_key_rule(start, observed_through, key@)
))]
pub fn cloud_observation_key(start: &str, observed_through: &str) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("observation:cloud:");
    }
    let mut key = "observation:cloud:".to_owned();
    key.push_str(start);
    key.push(':');
    key.push_str(observed_through);
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetSpendSettingsFields<P, O, C> {
    pub platform: Option<P>,
    pub revision: u64,
    pub operator_control: O,
    pub ceilings: C,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures budget_spend_settings_fields_rule(platform, revision, operator_control, ceilings, &fields)
))]
pub fn budget_spend_settings_fields<P, O, C>(
    platform: Option<P>,
    revision: u64,
    operator_control: O,
    ceilings: C,
) -> BudgetSpendSettingsFields<P, O, C> {
    BudgetSpendSettingsFields {
        platform,
        revision,
        operator_control,
        ceilings,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures budget_spend_admission_settings_rule(read, absent_ceilings, &selected)
))]
pub fn budget_spend_admission_settings<P, C>(
    read: Option<BudgetSpendSettingsFields<P, OperatorAdmissionState, C>>,
    absent_ceilings: C,
) -> BudgetSpendSettingsFields<P, OperatorAdmissionState, C> {
    match read {
        Some(settings) => settings,
        None => BudgetSpendSettingsFields {
            platform: None,
            revision: 0,
            operator_control: OperatorAdmissionState::Open,
            ceilings: absent_ceilings,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence =>
    ensures cloud_observation_counter_fence_rule(counters, fence)
))]
pub fn cloud_observation_counter_fence<C>(counters: Option<&C>) -> bool {
    counters.is_some()
}
