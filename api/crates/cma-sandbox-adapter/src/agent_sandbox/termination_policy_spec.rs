verus! {

pub open spec fn runtime_termination_rule<Time>(
    current: Option<TerminationObservation<'_, Time>>,
    previous: Option<TerminationObservation<'_, Time>>,
    result: Option<(bool, &Time)>,
) -> bool {
    let selected = if current is Some { current } else { previous };
    match result {
        None => selected is None || selected->Some_0.1 is None,
        Some((oom, finished_at)) => selected is Some
            && selected->Some_0.1 == Some(finished_at)
            && (oom <==> selected->Some_0.0 is Some && selected->Some_0.0->Some_0@ == "OOMKilled"@),
    }
}

}
