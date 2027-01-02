verus! {

pub open spec fn lifecycle_write_filter_result<'a, P>(
    id: &'a str,
    status: &'a str,
    terminal: [&'a str; 3],
    expected_fence: Option<i64>,
    additional: Option<P>,
    result: LifecycleWriteFilter<'a, P>,
) -> bool {
    &&& result.id@ == id@
    &&& result.status@ == status@
    &&& result.nonterminal@ == terminal@
    &&& result.additional == additional
    &&& result.status_type@ == "string"@
    &&& match result.lease {
        LifecycleLeasePredicate::Exact { fence, scalar_types } =>
            expected_fence == Some(fence)
                && scalar_types@[0]@ == "int"@ && scalar_types@[1]@ == "long"@,
        LifecycleLeasePredicate::Vacant { envelope_types } =>
            expected_fence is None
                && envelope_types@[0]@ == "missing"@ && envelope_types@[1]@ == "null"@,
    }
}

pub open spec fn lifecycle_write_fence_result(
    observed: Option<Option<i64>>,
    expected: Option<i64>,
    result: LifecycleFenceRead,
) -> bool {
    let present = observed matches Some(Some(_));
    let matches = observed matches Some(Some(value)) && expected == Some(value);
    &&& (result is Superseded <==> !present)
    &&& (result is Current <==> matches)
    &&& (result is Stale <==> present && !matches)
}

pub open spec fn lifecycle_preemption_result(
    current: Option<i64>,
    has_set: bool,
    result: Option<LifecyclePreemption>,
) -> bool {
    let exhausted = current == Some(i64::MAX);
    &&& (result is None <==> exhausted)
    &&& (result matches Some(plan) ==>
        plan.current == current && plan.create_set == !has_set
            && plan.next as int == match current { Some(fence) => fence as int + 1, None => 1 })
}

}
