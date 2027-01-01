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

pub open spec fn predecessor_store_refusal_rule(
    fault: PredecessorStoreFault, refusal: PredecessorRefusal,
) -> bool {
    &&& (refusal == PredecessorRefusal::CustodyLost <==> fault is Conflict || fault is NotFound)
    &&& (refusal == PredecessorRefusal::RetainedRuntimeUnverified <==> fault is RetainedRuntimeUnverified)
    &&& (refusal == PredecessorRefusal::RetrySeconds(1) <==> fault is Unavailable)
    &&& (refusal == PredecessorRefusal::Fatal <==> fault is Other)
}

pub open spec fn predecessor_controller_rule(expected: &str, controller: &str, allowed: bool) -> bool {
    allowed <==> expected@ == controller@
}

pub open spec fn predecessor_replacement_boot_rule(
    original_handle: &str, original_boot: &str, observed_handle: &str, observed_boot: &str,
    running: bool, allowed: bool,
) -> bool {
    allowed <==> (observed_handle@ == original_handle@ && observed_boot@ != original_boot@ && running)
}

pub open spec fn predecessor_current_boot_rule(
    current: bool, boot: Option<&str>, selected: Option<&str>,
) -> bool {
    &&& (selected is Some <==> current && boot is Some)
    &&& (selected is Some ==> selected == boot)
}

}
