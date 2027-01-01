use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn guarded_lifecycle_read_rule(id: &str, result: GuardedLifecycleRead<'_>) -> bool {
    &&& result.id == id
    &&& result.projection@[0] == ("_id", 0)
    &&& result.projection@[1] == ("op_lease", 1)
    &&& result.projection@[2] == ("status", 1)
    &&& result.comment == "lifecycle.read_fence"
}

pub open spec fn guarded_path_contains_rule(parent: Seq<u8>, path: Seq<u8>, result: bool) -> bool {
    result <==> (parent.len() <= path.len()
        && (parent.len() == path.len() || path[parent.len() as int] == 46u8)
        && forall |i: int| 0 <= i < parent.len() ==> #[trigger] parent[i] == #[trigger] path[i])
}

pub open spec fn guarded_path_overlap_rule(path: Seq<u8>, protected: Seq<u8>, result: bool) -> bool {
    result <==> (guarded_path_contains_rule(path, protected, true)
        || guarded_path_contains_rule(protected, path, true))
}

pub open spec fn guarded_fence_read_rule(stored: Option<i64>, expected: Option<i64>, result: FenceCheck) -> bool {
    &&& (result is Current) <==> (stored is Some && stored == expected)
    &&& (result is StaleFence) <==> (stored is Some && stored != expected)
    &&& (result is Superseded) <==> (stored is None)
}

pub open spec fn guarded_next_fence_rule(current: Option<i64>, result: Option<i64>) -> bool {
    let start = if current is Some { current->Some_0 as int } else { 0 };
    &&& (result is None) <==> (start == i64::MAX as int)
    &&& (result is Some) ==> result->Some_0 as int == start + 1
}

pub open spec fn guarded_transition_miss_rule(fence: FenceCheck, result: TransitionOutcome) -> bool {
    &&& (result is StaleFence) <==> (fence is StaleFence)
    &&& (result is Superseded) <==> !(fence is StaleFence)
}

pub open spec fn guarded_terminal_rule(schema: &LifecycleSchema, status: &str, result: bool) -> bool {
    result <==> (status@ == schema.terminal@[0]@ || status@ == schema.terminal@[1]@
        || status@ == schema.terminal@[2]@)
}

pub open spec fn guarded_generation_path_rule(
    schema: &LifecycleSchema, field: NestedGeneration, result: &str,
) -> bool {
    &&& (field is First) ==> result@ == schema.nested_generations@[0]@
    &&& (field is Second) ==> result@ == schema.nested_generations@[1]@
}

pub open spec fn guarded_terminal_statuses_rule(schema: &LifecycleSchema, result: [&str; 3]) -> bool {
    &&& result@[0]@ == schema.terminal@[0]@
    &&& result@[1]@ == schema.terminal@[1]@
    &&& result@[2]@ == schema.terminal@[2]@
}

pub open spec fn guarded_generation_fields_rule(schema: &LifecycleSchema, result: [&str; 3]) -> bool {
    &&& result@[0]@ == "op_lease"@
    &&& result@[1]@ == "status"@
    &&& result@[2]@ == schema.generation@
}

pub open spec fn guarded_nested_fields_rule(schema: &LifecycleSchema, result: [&str; 7]) -> bool {
    &&& result@[0]@ == "op_lease"@
    &&& result@[1]@ == "status"@
    &&& result@[2]@ == schema.generation@
    &&& result@[3]@ == "record.op_lease"@
    &&& result@[4]@ == "record.status"@
    &&& result@[5]@ == schema.nested_generations@[0]@
    &&& result@[6]@ == schema.nested_generations@[1]@
}

pub open spec fn guarded_update_operator_rule(
    operator: Seq<u8>, has_document: bool, result: GuardedUpdateOperator,
) -> bool {
    let operator_name = operator.len() > 0 && operator[0] == b'$';
    let rename = operator =~= seq![b'$', b'r', b'e', b'n', b'a', b'm', b'e'];
    &&& (result is InvalidDocument) <==> !has_document
    &&& (result is InvalidOperator) <==> (has_document && !operator_name)
    &&& (result is Rename) <==> (has_document && rename)
    &&& (result is Update) <==> (has_document && operator_name && !rename)
}

pub open spec fn guarded_write_matched_rule(matches: u64, result: bool) -> bool {
    result <==> matches != 0
}

pub open spec fn guarded_side_write_outcome_rule(matches: u64, result: TransitionOutcome) -> bool {
    &&& (result is Applied) <==> matches != 0
    &&& (result is Superseded) <==> matches == 0
}

pub open spec fn guarded_preemption_miss_rule(fence: FenceCheck, result: PreemptionOutcome) -> bool {
    &&& (result is StaleFence) <==> (fence is StaleFence)
    &&& (result is Superseded) <==> !(fence is StaleFence)
}

pub open spec fn guarded_lease_filter_rule(expected: Option<i64>, result: GuardedLeaseFilter) -> bool {
    match result {
        GuardedLeaseFilter::Vacant => expected is None,
        GuardedLeaseFilter::Exact(fence) => expected == Some(fence),
    }
}

pub open spec fn guarded_additional_predicate_rule<T>(predicate: T, empty: bool, result: Option<T>) -> bool {
    &&& (result is None) <==> empty
    &&& (result is Some) ==> result->Some_0 == predicate
}

pub open spec fn guarded_lease_record_rule<T>(
    observed: ObservedLease<T>, result: Result<Option<T>, &str>,
) -> bool {
    match observed {
        ObservedLease::Vacant => result == Ok(None),
        ObservedLease::Envelope(lease) => result == Ok(Some(lease)),
        ObservedLease::Malformed => result is Err && result->Err_0@ == "invalid stored op_lease"@,
    }
}

pub open spec fn guarded_lease_integer_rule(
    observed: Option<i64>, result: Result<i64, &str>,
) -> bool {
    &&& (result is Ok) <==> (observed is Some && observed->Some_0 >= 0)
    &&& (result is Ok) ==> observed == Some(result->Ok_0)
    &&& (observed is None) ==> (result is Err && result->Err_0@ == "invalid stored op_fence"@)
    &&& (observed is Some && observed->Some_0 < 0) ==>
        (result is Err && result->Err_0@ == "op_fence must not be negative"@)
}

pub open spec fn guarded_preemption_write_rule(
    current: Option<i64>, has_set: bool, result: Option<GuardedPreemptionWrite>,
) -> bool {
    let prior = if current is Some { current->Some_0 as int } else { 0 };
    &&& (result is None) <==> (prior == i64::MAX as int)
    &&& (result is Some) ==> (result->Some_0.next_fence as int == prior + 1
        && result->Some_0.create_set == !has_set)
}

pub open spec fn guarded_update_touches_rule(
    operator: GuardedUpdateOperator, path: Seq<u8>, destination: Option<&[u8]>,
    protected: Seq<u8>, result: bool,
) -> bool {
    result <==> (guarded_path_overlap_rule(path, protected, true)
        || ((operator is Rename) && (destination is Some)
            && guarded_path_overlap_rule(destination->Some_0@, protected, true)))
}

pub open spec fn guarded_fields_touched_rule(
    operator: GuardedUpdateOperator, path: Seq<u8>, destination: Option<&[u8]>,
    protected: Seq<&str>, touched: bool,
) -> bool {
    touched <==> exists |i: int| 0 <= i < protected.len()
        && guarded_update_touches_rule(operator, path, destination, (#[trigger] protected[i]).spec_bytes(), true)
}

pub open spec fn guarded_preemption_read_rule<T>(
    schema: &LifecycleSchema, observed: Option<(T, Option<&str>)>, result: Option<T>,
) -> bool {
    let stored_status = if observed is Some { observed->Some_0.1 } else { None };
    let terminal = stored_status is Some && guarded_terminal_rule(schema, stored_status->Some_0, true);
    &&& (result is Some) <==> ((observed is Some) && !terminal)
    &&& (result is Some) ==> result->Some_0 == observed->Some_0.0
}

} // verus!
