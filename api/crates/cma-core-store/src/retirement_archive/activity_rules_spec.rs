verus! {

pub open spec fn archive_activity_probe_rule(probe: ActivityProbe) -> bool {
    &&& probe.collection@ == "activity"@
    &&& probe.kind_field@ == "record.target.kind"@
    &&& probe.kind@ == "resource"@
    &&& probe.target_field@ == "record.target.id"@
    &&& probe.encoded_path@ == "^/.*%"@
    &&& probe.timeout_seconds == 30
}

pub open spec fn archive_activity_selection_rule<T>(
    encoded_path_found: bool,
    resources: &[T],
    sandboxes: &[T],
    result: Option<ActivitySelection<T>>,
) -> bool {
    if encoded_path_found {
        result is None
    } else {
        result matches Some(plan)
            && plan.resources@ == resources@
            && plan.sandboxes@ == sandboxes@
            && plan.sandbox_prefix@ == "sandbox:"@
            && plan.api_path@ == "^/api/v1/"@
            && plan.target_expression@ == "$record.target.id"@
            && plan.empty_target@ == ""@
            && plan.segment_separator@ == "/"@
            && plan.matches_greater_than == 0
    }
}

}
