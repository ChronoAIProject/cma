verus! {

pub open spec fn cloud_observation_input_rule(
    observed_through: u64, now: u64, units: u64, allowed: bool,
) -> bool {
    allowed == (observed_through <= now && units <= 9_007_199_254_740_991)
}

pub open spec fn cloud_observation_period_rule(
    observed_through: u64, start: u64, end: u64, allowed: bool,
) -> bool {
    allowed == (start <= observed_through <= end)
}

pub open spec fn cloud_observation_write_rule(
    retained_units: Option<u64>, proposed_units: u64, write: CloudObservationWrite,
) -> bool {
    match write {
        CloudObservationWrite::Insert => retained_units.is_none(),
        CloudObservationWrite::Replay => retained_units == Some(proposed_units),
        CloudObservationWrite::Conflict => retained_units matches Some(units) && units != proposed_units,
    }
}

pub open spec fn budget_spend_policy_rule<P>(
    read: Option<(Option<P>, u64)>, selected: (Option<P>, u64),
) -> bool {
    &&& (read.is_none() ==> selected == (None, 0))
    &&& (read.is_some() ==> selected == read.unwrap())
}

pub open spec fn budget_spend_admission_state_rule(
    admission: Option<PlatformAdmissionState>, operator: OperatorAdmissionState,
    state: &PlatformAdmissionState,
) -> bool {
    &&& state.operator_control == operator
    &&& (admission.is_none() ==> !state.configured && state.closures@.len() == 0)
    &&& (admission.is_some() ==> state.configured == admission.unwrap().configured
        && state.closures@ == admission.unwrap().closures@)
}

pub open spec fn budget_spend_read_state_rule(
    revision: u64, evidence: Option<BudgetSpendEvidence>, state: &PlatformSpendState,
) -> bool {
    &&& state.settings_revision == revision
    &&& state.metering_enabled == evidence.is_some()
    &&& (evidence.is_none() ==> state.levels.is_none()
        && state.committed.is_none() && state.ledger.is_none())
    &&& (evidence.is_some() ==> state.levels == evidence.unwrap().levels
        && state.committed == evidence.unwrap().committed && state.ledger == evidence.unwrap().ledger)
}

pub open spec fn cloud_observation_record_rule(
    observed_through: u64, units: u64, now: u64, revision: u64, record: &CloudObservation,
) -> bool {
    &&& record.observed_through == observed_through
    &&& record.units == units
    &&& record.recorded_at == now
    &&& record.settings_revision == revision
}

pub open spec fn budget_spend_settings_decode_rule<T, E>(
    read: Option<Result<T, E>>, decoded: Result<Option<T>, E>,
) -> bool {
    &&& (read.is_none() ==> decoded == Ok(None))
    &&& (read matches Some(Ok(value)) ==> decoded == Ok(Some(value)))
    &&& (read matches Some(Err(error)) ==> decoded == Err(error))
}

pub open spec fn cloud_observation_key_rule(start: &str, observed_through: &str, text: Seq<char>) -> bool {
    text =~= "observation:cloud:"@ + start@ + seq![':'] + observed_through@
}

pub open spec fn budget_spend_settings_fields_rule<P, O, C>(
    platform: Option<P>, revision: u64, operator: O, ceilings: C,
    fields: &BudgetSpendSettingsFields<P, O, C>,
) -> bool {
    &&& fields.platform == platform
    &&& fields.revision == revision
    &&& fields.operator_control == operator
    &&& fields.ceilings == ceilings
}

pub open spec fn budget_spend_admission_settings_rule<P, C>(
    read: Option<BudgetSpendSettingsFields<P, OperatorAdmissionState, C>>,
    absent_ceilings: C,
    selected: &BudgetSpendSettingsFields<P, OperatorAdmissionState, C>,
) -> bool {
    match read {
        Some(settings) => {
            &&& selected.platform == settings.platform
            &&& selected.revision == settings.revision
            &&& selected.operator_control == settings.operator_control
            &&& selected.ceilings == settings.ceilings
        }
        None => {
            &&& selected.platform.is_none()
            &&& selected.revision == 0
            &&& selected.operator_control is Open
            &&& selected.ceilings == absent_ceilings
        }
    }
}

pub open spec fn cloud_observation_counter_fence_rule<C>(
    counters: Option<&C>, fence: bool,
) -> bool {
    fence == (counters is Some)
}

}
