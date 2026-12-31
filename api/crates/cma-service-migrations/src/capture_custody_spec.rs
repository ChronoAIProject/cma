verus! {

pub open spec fn capture_scalar_equal_rule(left: CaptureScalar<'_>, right: CaptureScalar<'_>, result: bool) -> bool {
    result <==>
        (left is Missing && right is Missing)
        || (left is Null && right is Null)
        || (left matches CaptureScalar::Int32(a) && right matches CaptureScalar::Int32(b) && a == b)
        || (left matches CaptureScalar::Int64(a) && right matches CaptureScalar::Int64(b) && a == b)
        || (left matches CaptureScalar::Text(a) && right matches CaptureScalar::Text(b) && a@ == b@)
}

pub open spec fn capture_field_presence_rule(cell: CaptureScalar<'_>, result: usize) -> bool {
    result == if cell is Missing { 0usize } else { 1usize }
}

pub open spec fn capture_runtime_inventory_rule(runtime: &CaptureRuntime<'_>, result: bool) -> bool {
    let count = |field: CaptureScalar<'_>| if field is Missing { 0 as int } else { 1 as int };
    result <==> runtime.total_fields as int == count(runtime.id) + count(runtime.version)
        + count(runtime.bound_at) + count(runtime.generation) + count(runtime.boot)
}

pub open spec fn capture_runtime_matches_rule(recorded: Option<&CaptureRuntime<'_>>, held: &CaptureRuntime<'_>, result: bool) -> bool {
    result <==> (recorded matches Some(actual) &&
        capture_runtime_inventory_rule(actual, true) && capture_runtime_inventory_rule(held, true)
        && capture_scalar_equal_rule(actual.id, held.id, true)
        && capture_scalar_equal_rule(actual.version, held.version, true)
        && capture_scalar_equal_rule(actual.bound_at, held.bound_at, true)
        && capture_scalar_equal_rule(actual.generation, held.generation, true)
        && capture_scalar_equal_rule(actual.boot, held.boot, true))
}

pub open spec fn capture_optional_int_rule(observed: CaptureScalar<'_>, result: CaptureIntField) -> bool {
    &&& result is Missing <==> observed is Missing || observed is Null
    &&& result is Value <==> observed is Int32 || observed is Int64
    &&& observed matches CaptureScalar::Int32(value) ==> result == CaptureIntField::Value(value as i64)
    &&& observed matches CaptureScalar::Int64(value) ==> result == CaptureIntField::Value(value)
}

pub open spec fn capture_counter_default_rule(observed: CaptureScalar<'_>, result: Option<i64>) -> bool {
    &&& result is Some <==> observed is Missing || observed is Int32 || observed is Int64
    &&& observed is Missing ==> result == Some(0i64)
    &&& observed matches CaptureScalar::Int32(value) ==> result == Some(value as i64)
    &&& observed matches CaptureScalar::Int64(value) ==> result == Some(value)
}

pub open spec fn capture_operation_identity_rule(recorded: &str, expected: &str, result: bool) -> bool {
    result <==> recorded@ == expected@
}

pub open spec fn capture_fence_fields_rule<T>(fields: &CaptureFenceFields<T>, result: Seq<FenceField<'_, T>>) -> bool {
    &&& result.len() == 6
    &&& super::capture_rules::fence_field_rule("$revision", &fields.revision, &result[0])
    &&& super::capture_rules::fence_field_rule("$record.revision", &fields.record_revision, &result[1])
    &&& super::capture_rules::fence_field_rule("$op_fence", &fields.operation_fence, &result[2])
    &&& super::capture_rules::fence_field_rule("$op_lease", &fields.operation_lease, &result[3])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.checkpoint_capture.work.next_fence", &fields.next_work_fence, &result[4])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.checkpoint_capture.work.lease", &fields.work_lease, &result[5])
}

pub open spec fn capture_operation_lease_rules<T>(observed: &Option<(Option<T>, Option<T>)>, result: &Option<[FenceField<'_, T>; 2]>) -> bool {
    &&& result is Some <==> observed is Some
    &&& result matches Some(fields) ==> observed matches Some((operation, admitted))
        && super::capture_rules::fence_field_rule("$op_lease.op_fence", operation, &fields@[0])
        && super::capture_rules::fence_field_rule("$op_lease.admitted_fence", admitted, &fields@[1])
}

pub open spec fn capture_work_lease_fields_rule<T>(observed: &Option<Option<T>>, result: &Option<FenceField<'_, T>>) -> bool {
    &&& result is Some <==> observed is Some
    &&& result matches Some(field) ==> observed matches Some(value)
        && super::capture_rules::fence_field_rule("$record.lifecycle.checkpoint_capture.work.lease.fence", value, field)
}

pub open spec fn capture_parent_fields_rule<T>(fields: &CaptureParentFields<T>, result: Seq<FenceField<'_, T>>) -> bool {
    &&& result.len() == 8
    &&& super::capture_rules::fence_field_rule("$record.id", &fields.identity, &result[0])
    &&& super::capture_rules::fence_field_rule("$status", &fields.status, &result[1])
    &&& super::capture_rules::fence_field_rule("$record.status", &fields.embedded_status, &result[2])
    &&& super::capture_rules::fence_field_rule("$record.runtime", &fields.runtime, &result[3])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.operation", &fields.lifecycle_operation, &result[4])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.next_authority", &fields.next_authority, &result[5])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.checkpoint_epoch_high_water", &fields.epoch_high_water, &result[6])
    &&& super::capture_rules::fence_field_rule("$record.lifecycle.checkpoint_capture", &fields.hold, &result[7])
}

}

verus! {

pub open spec fn capture_outcome_rule<Clock, Row>(
    write: &super::capture_rules::CaptureWrite, capture_id: &str, clock: Clock, predecessor: Row,
    result: &CaptureOutcome<'_, Clock, Row>,
) -> bool {
    &&& result.category@ == "abandoned"@ && result.capture_id == capture_id
    &&& result.revision == write.revision && result.epoch == write.epoch
    &&& result.abandoned_at == clock && result.predecessor == predecessor
}

pub open spec fn capture_release_candidate_rule<T>(observed: &Option<T>, result: &CaptureReleaseCandidate<T>) -> bool {
    match observed {
        Some(row) => result == &CaptureReleaseCandidate::StillHeld(*row),
        None => result is AlreadyAbsent,
    }
}

pub open spec fn capture_token_seed_rule(operation: &str, generation: i64, result: CaptureTokenSeed<'_>) -> bool {
    &&& result is Raw <==> generation == 0
    &&& result is Continuation <==> generation > 0
    &&& result matches CaptureTokenSeed::Raw(original) ==> original == operation
    &&& result matches CaptureTokenSeed::Continuation { operation: original, qualifier, generation: bound } ==>
        original == operation && qualifier@ == "writer-hold"@ && bound == generation
}

pub open spec fn capture_operation_present_rule(observed: CaptureScalar<'_>, result: bool) -> bool {
    !result <==> observed is Missing || observed is Null
}

}
