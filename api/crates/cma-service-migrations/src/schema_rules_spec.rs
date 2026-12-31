verus! {

pub open spec fn schema_mode_rule(describing: bool, inspecting: bool, result: SchemaMode) -> bool {
    &&& result is Describe <==> describing
    &&& result is Apply <==> !describing && !inspecting
}

pub open spec fn migration_update_rule(many: bool, upsert: bool, result: UpdatePlan) -> bool {
    &&& result is Many <==> many
    &&& (result matches UpdatePlan::Many { upsert: actual } ==> actual == upsert)
    &&& (result matches UpdatePlan::One { upsert: actual } ==> actual == upsert)
}

pub open spec fn namespace_missing_rule(command_code: Option<i32>, result: bool) -> bool {
    result <==> command_code == Some(26)
}

pub open spec fn index_options_rule(expected: &IndexFields<'_>, actual: &IndexFields<'_>, result: bool) -> bool {
    let name_ok = (expected.name matches Some(name) ==> (actual.name matches Some(value) && name@ == value@));
    let flags_ok = (expected.unique == Some(true), expected.sparse == Some(true), expected.hidden == Some(true))
        == (actual.unique == Some(true), actual.sparse == Some(true), actual.hidden == Some(true));
    result <==> name_ok && flags_ok && expected.expire_after == actual.expire_after
        && !(expected.collation_present || actual.collation_present)
}

pub open spec fn duration_equal_rule(expected: Option<(u64, u32)>, actual: Option<(u64, u32)>, result: bool) -> bool {
    result <==> expected == actual
}

pub open spec fn text_index_key_rule(value: Option<&str>, result: bool) -> bool {
    result <==> (value matches Some(kind) && kind@ == "text"@)
}

pub open spec fn text_language_rule(expected: Option<&str>, observed: Option<&str>, default: &str, result: bool) -> bool {
    result <==> (observed matches Some(language)
        && (expected matches Some(want) ==> language@ == want@)
        && (expected is None ==> language@ == default@))
}

pub open spec fn index_name_conflict_rule(requested: Option<&str>, present: Option<&str>, result: bool) -> bool {
    result <==> (requested matches Some(name) && (present matches Some(other) && name@ == other@))
}


pub open spec fn schema_absence_rule<T>(observation: Option<&T>, result: bool) -> bool {
    result <==> observation is Some
}

pub open spec fn schema_history_rule<T>(observation: Option<&T>, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> observation is None
    &&& result matches Err(reason) ==> reason@ == "unsupported legacy migration history"@
}

pub open spec fn schema_name_rule(name: Option<&str>, result: bool) -> bool {
    result <==> name is None
}

}

verus! {

pub open spec fn exact_index_action_rule(accepted: bool, mode: SchemaMode, result: ExactIndexAction) -> bool {
    &&& result is Accepted <==> accepted
    &&& result is InspectPredecessor <==> !accepted && mode is Inspect
}

pub open spec fn absent_namespace_rule(code: Option<i32>, mode: SchemaMode, result: bool) -> bool {
    result <==> mode is Inspect && code == Some(26)
}

pub open spec fn version_marker_plan_rule<T>(
    collection: &str, id: &str, field: &str, recognized: &[i32], target: i32,
    fields: T, strict_int32: bool, result: &MarkerPlan<'_, T>,
) -> bool {
    &&& (result.collection, result.id, result.field) == (collection, id, field)
    &&& result.recognized == recognized && result.target == target
    &&& result.additional_fields == fields && result.strict_int32 == strict_int32
}

pub open spec fn schema_inspection_missing_rule(accepted: bool, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> accepted
    &&& result matches Err(reason) ==> reason@ == "migration index inventory drift"@
}

}
