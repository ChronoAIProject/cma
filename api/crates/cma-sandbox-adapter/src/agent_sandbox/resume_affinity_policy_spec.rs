verus! {

pub open spec fn resume_affinity_count_rule(occurrences: usize, owned: bool, result: bool) -> bool {
    result <==> (owned && occurrences == 1) || (!owned && occurrences == 0)
}

pub open spec fn resume_affinity_annotation_rule(actual: Option<&str>, desired: Option<&str>, result: bool) -> bool {
    result <==> match (actual, desired) {
        (None, None) => true,
        (Some(a), Some(d)) => a@ == d@,
        _ => false,
    }
}

pub open spec fn resume_affinity_cleared_node_rule<P, T>(current: Option<P>, cleared: Option<T>, result: Result<Option<T>, ()>) -> bool {
    if cleared.is_none() {
        result == Ok(None)
    } else if current.is_some() {
        result == Err(())
    } else {
        result == Ok(cleared)
    }
}

pub open spec fn resume_affinity_next_match_rule(
    cursor: usize, found: Option<usize>, live_len: usize, result: Option<usize>,
) -> bool {
    match found {
        Some(index) if cursor <= index && index < live_len => result == Some((index + 1) as usize),
        _ => result.is_none(),
    }
}

pub open spec fn resume_affinity_complete_rule(matched: usize, admitted: usize, result: bool) -> bool {
    result <==> matched == admitted
}

pub open spec fn resume_affinity_patch_plan_rule<T>(
    previous: Option<T>, next: Option<T>, result: Option<ResumeAffinityPatch<T>>,
) -> bool {
    match (previous, next, result) {
        (None, None, None) => true,
        (Some(old), None, Some(plan)) => plan.previous == Some(old) && plan.next.is_none() && plan.clear,
        (None, Some(new), Some(plan)) => plan.previous.is_none() && plan.next == Some(new) && !plan.clear,
        (Some(old), Some(new), Some(plan)) => plan.previous == Some(old) && plan.next == Some(new) && !plan.clear,
        _ => false,
    }
}

}
