use super::pause_rules::optional_text;

verus! {

pub open spec fn recorded_image_rule(recorded: Option<&str>, admitted: &str, result: Option<&str>) -> bool {
    match result {
        Some(image) => recorded == Some(image) && image@ == admitted@,
        None => recorded.is_none() || recorded.unwrap()@ != admitted@,
    }
}

pub open spec fn revive_generation_rule(image: &str, source: u64, successor: u64, result: bool) -> bool {
    result == (source as int + 1 <= successor as int && image@.len() > 0)
}

pub open spec fn stopped_predecessor_rule(source: RetainedSource<'_>, observed: StoppedPredecessor<'_>, result: bool) -> bool {
    result == (observed.resource_version@.len() > 0
        && (observed.uid@, Some(observed.home_identity@), observed.generation, Some(observed.image@))
            == (source.uid@, optional_text(source.home_identity), source.generation, optional_text(source.image)))
}

pub open spec fn revive_authority_rule(reviving: bool, claim_id: &str, observed_id: &str, reserved: u64, dispatch: u64, high_water: u64, has_runtime: bool, allowed: bool) -> bool {
    allowed == (reviving && !has_runtime && (claim_id@, reserved, high_water) == (observed_id@, dispatch, dispatch))
}

}
