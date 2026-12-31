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

}
