use cma_usage::{
    sandbox_usage::{Observation, SandboxUsage, UsageError, UsageEvent, UsageEventKind},
    usage_lifecycle_fold::{
        lifecycle_fold_entry, lifecycle_fold_previous, lifecycle_fold_state,
        lifecycle_fold_step, lifecycle_fold_step_rule, lifecycle_fold_trace, usage_lifecycle_fold,
    },
    usage_persistence::UsageSourceEvent,
};
use cma_types::clock::checked::timestamp;
use vstd::prelude::*;

verus! {

pub fn lifecycle_step_creates_the_first_matching_sandbox_at_birth(sandbox: &Observation<'_>)
    requires timestamp(vstd::utf8::encode_utf8(sandbox.created_at@), Some(20)),
{
    let first = UsageSourceEvent { seq: 1, at: sandbox.created_at };
    let result = lifecycle_fold_step(None, sandbox, &first, None);
    assert(result matches Ok(Some((state, event))) // checks lifecycle_fold_step_rule as sandbox_ledger_fold_step with usage_lifecycle_fold_client::lifecycle_step_creates_the_first_matching_sandbox_at_birth in usage_lifecycle_fold_boundary::lifecycle_fold_preserves_every_source_and_refuses_a_bad_second_timestamp
        && event.kind == UsageEventKind::Created && event.source_seq == 1
        && state.source_revision == sandbox.revision && state.complete_lifecycle);
}

pub fn lifecycle_fold_checks_a_bad_second_source_after_a_valid_first(
    sandbox: &Observation<'_>, bad_time: &str,
)
    requires
        timestamp(vstd::utf8::encode_utf8(sandbox.created_at@), Some(20)),
        timestamp(vstd::utf8::encode_utf8(bad_time@), Some(0)),
{
    let events = [
        UsageSourceEvent { seq: 1, at: sandbox.created_at },
        UsageSourceEvent { seq: 2, at: bad_time },
    ];
    let result = usage_lifecycle_fold(None, sandbox, &events, None);
    proof {
        assert(events@[0] == (UsageSourceEvent { seq: 1, at: sandbox.created_at }));
        assert(events@[1] == (UsageSourceEvent { seq: 2, at: bad_time }));
        assert forall |trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>|
            #[trigger] lifecycle_fold_trace(&None, sandbox, events@, None, trace) implies trace.len() <= 1 by {
            if trace.len() > 1 {
                assert(lifecycle_fold_entry(
                    &lifecycle_fold_state(&None, trace, 1), sandbox, &events@[1], None, trace[1],
                ));
                assert(false);
            }
        }
        if let Err(error) = &result {
            let trace = choose |trace: Seq<(Option<SandboxUsage>, Option<(SandboxUsage, UsageEvent)>)>|
                #[trigger] lifecycle_fold_trace(&None, sandbox, events@, None, trace)
                && trace.len() < events.len() && lifecycle_fold_step_rule(
                    lifecycle_fold_previous(&lifecycle_fold_state(&None, trace, trace.len() as int)),
                    sandbox, &events@[trace.len() as int], None, Err(*error),
                );
            assert(trace.len() > 0);
            assert(trace.len() == 1);
            assert(*error == UsageError::InvalidTime);
        }
    }
    assert(result == Err(UsageError::InvalidTime)); // checks usage_lifecycle_fold_rule as sandbox_ledger_fold with usage_lifecycle_fold_client::lifecycle_fold_checks_a_bad_second_source_after_a_valid_first in usage_lifecycle_fold_boundary::lifecycle_fold_preserves_every_source_and_refuses_a_bad_second_timestamp
}

}
