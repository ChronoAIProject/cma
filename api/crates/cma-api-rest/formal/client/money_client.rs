use cma_api_rest::money_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_spend_admission(authority: Result<(), u8>, service: Option<u16>, body: Result<u32, u8>) {
    let result = spend_admission(authority, service, body);
    assert(authority is Err ==> result == Err(SpendAdmissionError::Authority(authority->Err_0))); // checks spend_admission_rule with money_client::check_spend_admission in spend_refusals_precede_accounting_writes
    assert(authority is Ok && service.is_none() ==> result == Err(SpendAdmissionError::Unavailable));
    assert(authority is Ok && service.is_some() && body is Err ==> result == Err(SpendAdmissionError::InvalidBody));
    assert(authority is Ok && service.is_some() && body is Ok ==> result == Ok((service.unwrap(), body->Ok_0)));
    let accepted = spend_admission(Ok::<(), u8>(()), Some(5u16), Ok::<u32, u8>(7));
    let refused = spend_admission(Err(3u8), None::<u16>, Err::<u32, u8>(9));
    assert(accepted == Ok((5, 7)) && refused == Err(SpendAdmissionError::Authority(3)));
}

pub fn check_cloud_observation(observed: u64, now: Option<u64>, units: u64) {
    let result = cloud_observation(observed, now, units);
    assert(now.is_some() && observed > now.unwrap() ==> result == Err(ObservationError::Invalid)); // checks cloud_observation_rule with money_client::check_cloud_observation in spend_refusals_precede_accounting_writes
    assert(now.is_none() ==> result == Err(ObservationError::Unavailable));
    assert(result is Ok ==> now.is_some() && result == Ok((observed, units)) && units <= 9007199254740991);
    let accepted = cloud_observation(4, Some(4), 9007199254740991);
    let refused = cloud_observation(4, Some(4), 9007199254740992);
    assert(accepted == Ok((4, 9007199254740991)) && refused == Err(ObservationError::Invalid));
}

pub fn check_evaluated_time(seconds: u64) {
    let result = evaluated_time(seconds);
    assert(seconds > 0 ==> result == Some(seconds)); // checks evaluated_time_rule with money_client::check_evaluated_time in spend_refusals_precede_accounting_writes
    let zero = evaluated_time(0);
    let first = evaluated_time(1);
    assert(zero.is_none() && first == Some(1));
}

pub fn check_settings_replacement(concurrency: Option<Option<Option<u16>>>, budget: bool) {
    let result = settings_replacement(concurrency, budget);
    assert(concurrency.is_none() ==> result == ReplacementPlan::Edit { retain_budget: !budget, concurrency: ConcurrencyReplacement::RetainAll }); // checks settings_replacement_rule with money_client::check_settings_replacement in settings_writes_preserve_omitted_fields_and_refusal_order
    assert(!budget ==> match result { ReplacementPlan::Edit { retain_budget, .. } => retain_budget, _ => false });
    let complete = settings_replacement(Some(Some(None)), true);
    let omitted = settings_replacement(Some(None), false);
    assert(complete is Configure);
    assert(omitted == ReplacementPlan::Edit { retain_budget: true, concurrency: ConcurrencyReplacement::RetainAgentOpen });
}

pub fn check_agent_open_patch(value: Option<Option<u16>>, current: Option<u16>) {
    let result = agent_open_patch(value, current);
    assert(value.is_none() ==> result == current); // checks agent_open_patch_rule with money_client::check_agent_open_patch in settings_writes_preserve_omitted_fields_and_refusal_order
    let supplied = agent_open_patch(Some(Some(7)), Some(9));
    let explicit_null = agent_open_patch(Some(None), Some(9));
    assert(supplied == Some(7) && explicit_null.is_none());
}

pub fn check_decoded_patch_field(value: Option<u16>) {
    let result = decoded_patch_field(value);
    assert(value.is_none() ==> result is Null); // checks decoded_patch_field_rule with money_client::check_decoded_patch_field in settings_writes_preserve_omitted_fields_and_refusal_order
    let present = decoded_patch_field(Some(7u16));
    let null = decoded_patch_field(None::<u16>);
    assert(present == PatchField::Value(7) && !(null is Missing));
}

pub fn check_patch_presence(field: &PatchField<u16>) {
    let result = patch_presence(field);
    assert(field is Null ==> result is Null); // checks patch_presence_rule with money_client::check_patch_presence in settings_writes_preserve_omitted_fields_and_refusal_order
    let present = patch_presence(&PatchField::Value(7u16));
    let null = patch_presence(&PatchField::<u16>::Null);
    assert(present is Value && !(null is Value));
}

pub fn check_patch_value(field: PatchField<u16>) {
    let result = patch_value(field);
    assert(match field { PatchField::Value(value) => result == Some(value), _ => result.is_none() }); // checks patch_value_rule with money_client::check_patch_value in settings_writes_preserve_omitted_fields_and_refusal_order
    let present = patch_value(PatchField::Value(7u16));
    let null = patch_value(PatchField::<u16>::Null);
    assert(present == Some(7) && null.is_none());
}

pub fn check_settings_patch(fields: SettingsPatchPresence) {
    let result = settings_patch(fields);
    assert(fields.concurrency is Null ==> result == Err(PatchRefusal::Null("concurrency"))); // checks settings_patch_rule with money_client::check_settings_patch in settings_writes_preserve_omitted_fields_and_refusal_order
    let accepted = SettingsPatchPresence {
        concurrency: PatchPresence::Missing,
        model_budget: PatchPresence::Value,
        usage_reporting: PatchPresence::Missing,
        defaults: PatchPresence::Missing,
        inactivity: PatchPresence::Missing,
        retention: PatchPresence::Missing,
        limits: PatchPresence::Missing,
        triggers: PatchPresence::Missing,
        marketplace: PatchPresence::Missing,
    };
    let good = settings_patch(accepted);
    let ghost accepted_sections = patch_sections(accepted);
    assert(accepted_sections.len() == 8);
    assert(accepted_sections[0].0 is Value);
    assert forall|i: int| 0 <= i < 8 implies !(#[trigger] accepted_sections[i].0 is Null) by {
        assert(accepted_sections[0].0 is Value && accepted_sections[1].0 is Missing);
        assert(accepted_sections[2].0 is Missing && accepted_sections[3].0 is Missing && accepted_sections[4].0 is Missing);
        assert(accepted_sections[5].0 is Missing && accepted_sections[6].0 is Missing && accepted_sections[7].0 is Missing);
    }
    assert(good.is_ok());
    let refused = SettingsPatchPresence {
        concurrency: PatchPresence::Null,
        model_budget: PatchPresence::Null,
        ..accepted
    };
    let both_null = settings_patch(refused);
    assert(both_null == Err(PatchRefusal::Null("concurrency")));
}

}
