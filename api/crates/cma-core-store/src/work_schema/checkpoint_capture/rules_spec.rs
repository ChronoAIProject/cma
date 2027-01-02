verus! {

pub open spec fn checkpoint_field_collision_rule(capture_id: bool, started_at: bool, result: bool) -> bool {
    !result <==> !capture_id && !started_at
}

pub open spec fn checkpoint_key_rule(key: &str, result: bool) -> bool {
    result <==> seq![
        "operation_id"@, "generation"@, "requested_at"@,
        "writer_resume_token"@, "writer_resume_generation"@,
    ].contains(key@)
}

pub open spec fn historical_checkpoint_keys_rule(keys: Seq<&str>) -> bool {
    forall |i: int| 0 <= i < keys.len() ==> checkpoint_key_rule(#[trigger] keys[i], true)
}

pub open spec fn checkpoint_number_rule(observed: Option<i64>, result: Option<u64>) -> bool {
    &&& result is Some <==> (observed matches Some(value) && value >= 0)
    &&& result matches Some(value) ==> (observed matches Some(signed) && value as int == signed as int)
}

pub open spec fn checkpoint_generation_rule(observed: Option<u64>, next: Option<u64>, result: Option<u64>) -> bool {
    &&& result is Some <==> (observed matches Some(generation) && next matches Some(bound)
        && 0 < generation < bound)
    &&& result is Some ==> result == observed
}

pub open spec fn checkpoint_resume_rule(observed: Option<Option<u64>>, result: Option<u64>) -> bool {
    &&& observed is None ==> result == Some(0u64)
    &&& observed matches Some(value) ==> result == value
}

pub open spec fn checkpoint_identity_rule(observed: &str, expected: &str, result: bool) -> bool {
    result <==> observed@ == expected@
}

pub open spec fn checkpoint_suffix_rule(generation: u64, result: bool) -> bool {
    !result <==> generation == 0
}


pub open spec fn checkpoint_capture_source_result<T>(observed: Option<(Option<u64>, StoredValue<T>)>, result: Result<Option<(Option<u64>, T)>, &'static str>) -> bool {
    match observed {
        Some((next, StoredValue::Present(capture))) => result == Ok(Some((next, capture))),
        Some((_, StoredValue::Malformed)) => result matches Err(error) && error@ == "invalid historical checkpoint capture authority"@,
        Some((_, StoredValue::Absent)) | None => result == Ok(None),
    }
}

}
