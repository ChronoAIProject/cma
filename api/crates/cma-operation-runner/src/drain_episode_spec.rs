verus! {

pub open spec fn drain_deadline_result(process_span_ns: i128, result: DrainDeadline) -> bool {
    (result is Process) <==> process_span_ns <= DRAIN_EPISODE_CAP_NS as i128
}

pub open spec fn drain_completion_label_result<T, E>(result: &Result<T, E>, label: &str) -> bool {
    (label@ == "complete"@ && result is Ok) || (label@ == "incomplete"@ && result is Err)
}

}
