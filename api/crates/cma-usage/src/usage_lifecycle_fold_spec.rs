use crate::sandbox_usage::{standard_observation_rule, usage_rebaseline_contract};

verus! {

pub open spec fn lifecycle_fold_step_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation<'_>, event: &UsageSourceEvent<'_>,
    expected_revision: Option<u64>, result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    let predecessor = if event.seq == 0 { 0int } else { event.seq - 1 };
    let revision = match expected_revision { Some(revision) => revision, None => sandbox.revision };
    match previous {
        Some(state) if state.source_seq != predecessor || state.source_revision != revision =>
            usage_rebaseline_contract(state, sandbox, event.seq, event.at, result),
        _ => standard_observation_rule(previous, sandbox, event.seq, event.at, false, result),
    }
}

pub open spec fn lifecycle_fold_previous(state: &Option<SandboxUsage>) -> Option<&SandboxUsage> {
    match state {
        Some(state) => Some(state),
        None => None,
    }
}

pub open spec fn lifecycle_fold_state(
    initial: &Option<SandboxUsage>, trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>,
    position: int,
) -> Option<SandboxUsage> {
    if position == 0 { *initial } else { trace[position - 1].0 }
}

pub open spec fn lifecycle_fold_entry(
    previous: &Option<SandboxUsage>, sandbox: &Observation<'_>, input: &UsageSourceEvent<'_>,
    expected_revision: Option<u64>, entry: (Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>),
) -> bool {
    &&& lifecycle_fold_step_rule(lifecycle_fold_previous(previous), sandbox, input, expected_revision, Ok(entry.1))
    &&& entry.0 == match entry.1 { Some((state, _)) => Some(state), None => *previous }
}

pub open spec fn lifecycle_fold_trace(
    initial: &Option<SandboxUsage>, sandbox: &Observation<'_>, events: Seq<UsageSourceEvent<'_>>,
    expected_revision: Option<u64>, trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>,
) -> bool {
    &&& trace.len() <= events.len()
    &&& forall |i: int| 0 <= i < trace.len() ==>
        #[trigger] lifecycle_fold_entry(
            &lifecycle_fold_state(initial, trace, i), sandbox, &events[i], expected_revision, trace[i],
        )
}

pub open spec fn lifecycle_fold_emitted(
    trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>,
) -> Seq<(SandboxUsage, UsageEvent)>
    decreases trace.len(),
{
    if trace.len() == 0 {
        Seq::empty()
    } else {
        let prefix = lifecycle_fold_emitted(trace.drop_last());
        match trace.last().1 { Some(emission) => prefix.push(emission), None => prefix }
    }
}

pub open spec fn usage_lifecycle_fold_rule(
    initial: &Option<SandboxUsage>, sandbox: &Observation<'_>, events: Seq<UsageSourceEvent<'_>>,
    expected_revision: Option<u64>, result: &Result<Vec<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    exists |trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>|
        #[trigger] lifecycle_fold_trace(initial, sandbox, events, expected_revision, trace)
        && match result {
            Ok(emitted) => trace.len() == events.len() && emitted@ == lifecycle_fold_emitted(trace),
            Err(error) => trace.len() < events.len() && lifecycle_fold_step_rule(
                lifecycle_fold_previous(&lifecycle_fold_state(initial, trace, trace.len() as int)),
                sandbox, &events[trace.len() as int], expected_revision, Err(*error),
            ),
        }
}

}
