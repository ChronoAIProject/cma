verus! {

pub open spec fn fence_field_rule<T>(path: &str, input: &Option<T>, result: &FenceField<'_, T>) -> bool {
    match input {
        None => result == &FenceField::Missing { path },
        Some(value) => result == &FenceField::Equal { path, value: *value },
    }
}

pub open spec fn release_revision_rule(outer: i64, inner: Option<i64>, result: bool) -> bool {
    result <==> outer >= 1 && inner == Some(outer)
}

pub open spec fn admitted_fence_rule(fence: i64, admitted: Option<i64>, result: bool) -> bool {
    result <==> fence >= 1 && (admitted matches Some(number) ==> 1 <= number <= fence)
}

pub open spec fn release_observation_rule(observed: &ReleaseObservations<'_>, result: bool) -> bool {
    let retained_state = observed.row_status@ == "active"@ || observed.row_status@ == "retiring"@ || observed.row_status@ == "failed"@;
    let same_parent = observed.record_id matches Some(parent) && parent@ == observed.row_id@
        && (observed.record_status matches Some(state) && state@ == observed.row_status@);
    let capturable_phase = observed.capture_phase matches Some(phase)
        && (phase@ == "capture"@ || phase@ == "resume_writers"@);
    result <==> retained_state && same_parent
        && !observed.lifecycle_operation_present && capturable_phase
        && 1 <= observed.epoch && 0 <= observed.high_water
}

pub open spec fn capture_write_rule(revision: i64, epoch: i64, high_water: i64, result: &Option<CaptureWrite>) -> bool {
    &&& result is None <==> revision == i64::MAX
    &&& result matches Some(write) ==> write.revision as int == revision as int + 1
        && write.epoch >= epoch && write.epoch >= high_water
        && (write.epoch == epoch || write.epoch == high_water)
}

pub open spec fn release_acknowledged_rule(modified: u64, result: bool) -> bool {
    result <==> modified == 1
}

pub open spec fn release_authority_generation_rule(generation: i64, next: Option<i64>, result: bool) -> bool {
    result <==> (next matches Some(limit) && 1 <= generation < limit)
}

pub open spec fn release_token_readback_rule(actual: &str, expected: &str, result: bool) -> bool {
    result <==> actual@ == expected@
}

pub open spec fn capture_byte_rule(value: Option<i64>, result: bool) -> bool {
    result <==> (value matches Some(integer) && 0 <= integer < 256)
}

pub open spec fn positive_timestamp_rule(millis: Option<i64>, result: bool) -> bool {
    result <==> (millis matches Some(at) && 0 <= at)
}


pub open spec fn capture_work_step_rule(field_count: usize, kind: Option<&str>, next_fence: i64, result: bool) -> bool {
    result <==> field_count == 1 && 1 <= next_fence
        && (kind matches Some(name) && name@ == "run_lifecycle_operation"@)
}

pub open spec fn capture_work_lease_rule(field_count: usize, fence: i64, next_fence: i64, result: bool) -> bool {
    result <==> field_count == 3 && 1 <= fence < next_fence
}

pub open spec fn attempts_fit_rule(attempts: i64, result: bool) -> bool {
    result <==> 0 <= attempts < 4_294_967_296
}

pub open spec fn resume_generation_rule(generation: i64, result: ResumeGeneration) -> bool {
    &&& result is Initial <==> generation == 0
    &&& result is Continuation <==> generation > 0
    &&& result matches ResumeGeneration::Continuation(current) ==> current == generation
}

pub open spec fn capture_fence_presence_rule<T>(observation: Option<&T>, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> observation is Some
    &&& (result matches Err(error) ==> error@ == "predecessor checkpoint capture fence changed during convergence"@)
}

pub open spec fn capture_operation_fence_rule(fence: i64, result: bool) -> bool {
    !result <==> fence < 0
}

}
