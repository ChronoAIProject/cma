verus! {
pub open spec fn title_watch_allows_work_rule(signal: Option<bool>, result: bool) -> bool {
    result <==> signal == Some(false)
}

pub open spec fn title_discovery_allowed_rule(querying: bool, queue_empty: bool, inflight: usize, capacity: usize, result: bool) -> bool {
    !result <==> (querying || !queue_empty || inflight >= capacity)
}

pub open spec fn title_start_allowed_rule(inflight: usize, capacity: usize, due: bool, result: bool) -> bool {
    !result <==> (!due || inflight >= capacity)
}

pub open spec fn title_queue_prefix_rule(rows: usize, result: usize) -> bool {
    result <= rows && result <= 20 && (result == rows || result == 20)
}

pub open spec fn title_queue_eligible(rows: Seq<&str>, in_flight: Seq<&str>, index: usize) -> bool {
    !crate::operation_rules::binding_alias_contains(in_flight, rows[index as int])
}

pub open spec fn title_queue_selection(rows: Seq<&str>, in_flight: Seq<&str>, prefix: int, selected: Seq<usize>) -> bool {
    &&& (forall |position: int| 0 <= position < selected.len() ==>
        ((#[trigger] selected[position] as int) < prefix && title_queue_eligible(rows, in_flight, selected[position])))
    &&& (forall |index: usize| (index as int) < prefix ==>
        (#[trigger] selected.contains(index) <==> title_queue_eligible(rows, in_flight, index)))
    &&& (forall |position: int| 0 < position < selected.len() ==>
        selected[position - 1] < #[trigger] selected[position])
}

pub open spec fn title_queue_limit(rows: int) -> int {
    if rows <= 20 { rows } else { 20 }
}

pub open spec fn title_queue_indices_rule(rows: &[&str], in_flight: &[&str], selected: Seq<usize>) -> bool {
    title_queue_selection(rows@, in_flight@, title_queue_limit(rows@.len() as int), selected)
}

pub open spec fn title_failure_label_rule(failure: TitleFailure, result: &str) -> bool {
    &&& (failure is InvalidHolder ==> result@ == "title work failed: invalid holder"@)
    &&& (failure is InconsistentEvidence ==> result@ == "title work failed: inconsistent evidence"@)
    &&& (failure is GenerationUnavailable ==> result@ == "title work failed: generation unavailable"@)
    &&& (failure is EffectUnknown ==> result@ == "title work failed: provider effect unresolved"@)
    &&& (failure is Budget ==> result@ == "title work failed: budget refused"@)
    &&& (failure is Store ==> result@ == "title work failed: store unavailable"@)
}
}
