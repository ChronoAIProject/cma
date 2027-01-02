//! Advance retained usage through every source event in lifecycle order.
use crate::{
    sandbox_usage::{observe, rebaseline, Observation, SandboxUsage, UsageError, UsageEvent},
    usage_store_rules::{usage_expected_source, usage_needs_rebaseline},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_lifecycle_fold_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UsageSourceEvent<'a> {
    pub seq: u64,
    pub at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    lifecycle_fold_step_rule(previous, sandbox, event, expected_revision, result)
))]
pub fn lifecycle_fold_step(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    event: &UsageSourceEvent<'_>,
    expected_revision: Option<u64>,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    let expected = usage_expected_source(event.seq, expected_revision, sandbox.revision);
    if let Some(previous) = previous {
        let retained = Some((previous.source_seq, previous.source_revision));
        if usage_needs_rebaseline(retained, expected) {
            return rebaseline(previous, sandbox, event.seq, event.at);
        }
    }
    observe(previous, sandbox, event.seq, event.at, false)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    usage_lifecycle_fold_rule(&initial, sandbox, events@, expected_revision, &result)
))]
pub fn usage_lifecycle_fold(
    initial: Option<SandboxUsage>,
    sandbox: &Observation<'_>,
    events: &[UsageSourceEvent<'_>],
    expected_revision: Option<u64>,
) -> Result<Vec<(SandboxUsage, UsageEvent)>, UsageError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost initial_state = initial;
        let ghost mut trace = Seq::<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>::empty();
    }
    let mut state = initial;
    let mut emitted = Vec::with_capacity(events.len());
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(lifecycle_fold_trace(&initial_state, sandbox, events@, expected_revision, trace)) by {
            reveal(lifecycle_fold_trace);
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= events.len(),
            initial_state == initial,
            trace.len() == index,
            lifecycle_fold_trace(&initial_state, sandbox, events@, expected_revision, trace),
            lifecycle_fold_state(&initial_state, trace, index as int) == state,
            emitted@ == lifecycle_fold_emitted(trace),
        decreases events.len() - index,
    ))]
    while index < events.len() {
        let outcome = match lifecycle_fold_step(state.as_ref(), sandbox, &events[index], expected_revision) {
            Ok(outcome) => outcome,
            Err(error) => {
                let result = Err(error);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(lifecycle_fold_previous(&lifecycle_fold_state(&initial_state, trace, index as int))
                        == lifecycle_fold_previous(&state));
                    assert(lifecycle_fold_step_rule(
                        lifecycle_fold_previous(&lifecycle_fold_state(&initial_state, trace, trace.len() as int)),
                        sandbox, &events@[trace.len() as int], expected_revision, Err(error),
                    ));
                    assert(usage_lifecycle_fold_rule(&initial, sandbox, events@, expected_revision, &result));
                }
                return result;
            }
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost emission = outcome; }
        if let Some((next, event)) = outcome {
            state = Some(next.clone());
            emitted.push((next, event));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = trace;
            assert(lifecycle_fold_entry(
                &lifecycle_fold_state(&initial_state, before, index as int), sandbox,
                &events@[index as int], expected_revision, (state, emission),
            )) by {
                reveal(lifecycle_fold_entry);
            }
            proof fn append_lifecycle_step(
                initial: &Option<SandboxUsage>, sandbox: &Observation<'_>,
                events: Seq<UsageSourceEvent<'_>>, expected_revision: Option<u64>,
                before: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>,
                entry: (Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>),
            )
                requires
                    lifecycle_fold_trace(initial, sandbox, events, expected_revision, before),
                    before.len() < events.len(),
                    lifecycle_fold_entry(
                        &lifecycle_fold_state(initial, before, before.len() as int), sandbox,
                        &events[before.len() as int], expected_revision, entry,
                    ),
                ensures lifecycle_fold_trace(initial, sandbox, events, expected_revision, before.push(entry)),
            {
                reveal(lifecycle_fold_trace);
                let after = before.push(entry);
                assert forall |i: int| 0 <= i < after.len() implies
                    #[trigger] lifecycle_fold_entry(
                        &lifecycle_fold_state(initial, after, i), sandbox, &events[i],
                        expected_revision, after[i],
                    ) by {
                    if i < before.len() {
                        assert(after[i] == before[i]);
                    } else {
                        assert(i == before.len());
                    }
                    if i > 0 {
                        assert(after[i - 1] == before[i - 1]);
                    }
                    assert(lifecycle_fold_state(initial, after, i) == lifecycle_fold_state(initial, before, i));
                    if i < before.len() {
                        assert(lifecycle_fold_entry(
                            &lifecycle_fold_state(initial, before, i), sandbox, &events[i],
                            expected_revision, before[i],
                        ));
                    }
                }
            }
            append_lifecycle_step(&initial_state, sandbox, events@, expected_revision, before, (state, emission));
            trace = before.push((state, emission));
            assert(trace.drop_last() =~= before);
            reveal_with_fuel(lifecycle_fold_emitted, 2);
        }
        index += 1;
    }
    Ok(emitted)
}
