verus! {

pub open spec fn spend_admission_rule<S, B, E, D>(
    authority: Result<(), E>, service: Option<S>, body: Result<B, D>,
    result: Result<(S, B), SpendAdmissionError<E>>,
) -> bool {
    &&& (authority is Err ==> result == Err(SpendAdmissionError::Authority(authority->Err_0)))
    &&& (result == Err(SpendAdmissionError::Unavailable) <==> authority is Ok && service.is_none())
    &&& (result == Err(SpendAdmissionError::InvalidBody) <==> authority is Ok && service.is_some() && body is Err)
    &&& (result is Ok <==> authority is Ok && service.is_some() && body is Ok)
    &&& (result is Ok ==> result->Ok_0 == (service.unwrap(), body->Ok_0))
}

pub open spec fn cloud_observation_rule(
    observed: u64, now: Option<u64>, units: u64, result: Result<(u64, u64), ObservationError>,
) -> bool {
    let admitted = now.is_some() && observed <= now.unwrap() && units < 9007199254740992;
    &&& (result is Ok <==> admitted)
    &&& (admitted ==> result == Ok((observed, units)))
    &&& (result == Err(ObservationError::Unavailable) <==> now.is_none())
    &&& (result == Err(ObservationError::Invalid) <==> now.is_some() && !admitted)
}

pub open spec fn evaluated_time_rule(seconds: u64, result: Option<u64>) -> bool {
    &&& (result.is_none() <==> seconds == 0)
    &&& (result.is_some() ==> result.unwrap() == seconds)
}

pub open spec fn settings_replacement_rule(
    concurrency: Option<Option<Option<u16>>>, budget: bool, result: ReplacementPlan,
) -> bool {
    let complete = concurrency.is_some() && concurrency.unwrap().is_some() && budget;
    match result {
        ReplacementPlan::Configure => complete,
        ReplacementPlan::Edit { retain_budget, concurrency: choice } => {
            &&& !complete
            &&& retain_budget == !budget
            &&& (choice is RetainAll <==> concurrency.is_none())
            &&& (choice is RetainAgentOpen <==> concurrency.is_some() && concurrency.unwrap().is_none())
            &&& (choice is UseSubmitted <==> concurrency.is_some() && concurrency.unwrap().is_some())
        }
    }
}


pub open spec fn agent_open_patch_rule(
    submitted: Option<Option<u16>>, current: Option<u16>, result: Option<u16>,
) -> bool {
    &&& (submitted.is_some() ==> result == submitted.unwrap())
    &&& (submitted.is_none() ==> result == current)
}

pub open spec fn decoded_patch_field_rule<T>(value: Option<T>, result: PatchField<T>) -> bool {
    &&& (value.is_none() <==> result is Null)
    &&& (value.is_some() ==> result == PatchField::Value(value.unwrap()))
}

pub open spec fn patch_presence_rule<T>(field: &PatchField<T>, result: PatchPresence) -> bool {
    &&& (field is Missing <==> result is Missing)
    &&& (field is Null <==> result is Null)
    &&& (field is Value <==> result is Value)
}

pub open spec fn patch_value_rule<T>(field: PatchField<T>, result: Option<T>) -> bool {
    match field {
        PatchField::Value(value) => result == Some(value),
        _ => result.is_none(),
    }
}

pub open spec fn patch_sections(fields: SettingsPatchPresence) -> Seq<(PatchPresence, &'static str)> {
    seq![(fields.model_budget, "model_budget"),
         (fields.usage_reporting, "usage_reporting"), (fields.defaults, "defaults"),
         (fields.inactivity, "inactivity"), (fields.retention, "retention"),
         (fields.limits, "limits"), (fields.triggers, "triggers"), (fields.marketplace, "marketplace")]
}

pub open spec fn settings_patch_rule(fields: SettingsPatchPresence, result: Result<(), PatchRefusal>) -> bool {
    let sections = patch_sections(fields);
    let any_value = fields.concurrency is Value
        || (exists|i: int| 0 <= i < sections.len() && #[trigger] sections[i].0 is Value);
    let any_null = exists|i: int| 0 <= i < sections.len() && #[trigger] sections[i].0 is Null;
    if fields.concurrency is Null {
        result == Err(PatchRefusal::Null("concurrency"))
    } else {
        &&& (result is Ok <==> !any_null && any_value)
        &&& (result == Err(PatchRefusal::Empty) <==> !any_null && !any_value)
        &&& (forall|i: int| 0 <= i < sections.len() && #[trigger] sections[i].0 is Null
            && (forall|earlier: int| 0 <= earlier < i ==> !(#[trigger] sections[earlier].0 is Null))
            ==> result == Err(PatchRefusal::Null(sections[i].1)))
    }
}

}
