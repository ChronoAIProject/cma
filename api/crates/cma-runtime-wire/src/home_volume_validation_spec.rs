use crate::home_volume::volume_identifier_rule;

verus! {

pub open spec fn home_volume_policy_valid_result(capacity: u32, storage: &str, mode: HomeVolumeMode, template: &str, generation: &str, result: bool) -> bool {
    let shape = match mode {
        HomeVolumeMode::LegacySnapshot => volume_identifier_rule(template) && volume_identifier_rule(generation),
        HomeVolumeMode::NativeVctEmptyV1 | HomeVolumeMode::NativeVctFullHomeV2 => template@.len() == 0 && generation@.len() == 0,
    };
    result <==> 1 <= capacity <= 1_024 && volume_identifier_rule(storage) && shape
}

pub open spec fn home_volume_request_result<'a, E>(observed: HomeRequestObservation<'a, E>, result: HomeRequestAction<'a, E>) -> bool {
    use HomeRequestObservation as Observation;
    use HomeRequestAction as Action;
    match observed {
        Observation::Policy(Err(error), _) | Observation::Scope(Err(error)) => result == Action::Refuse(error),
        Observation::Policy(Ok(()), Some(scope)) => result == Action::ValidateScope(scope),
        Observation::Policy(Ok(()), None) | Observation::Scope(Ok(())) => result is ValidateIdentity,
        Observation::Identity { volume, sandbox } => if volume_identifier_rule(volume) && volume_identifier_rule(sandbox) { result is Ready } else { result is InvalidIdentity },
    }
}

}
