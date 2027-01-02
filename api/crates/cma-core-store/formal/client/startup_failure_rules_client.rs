use cma_core_store::operation_rules::startup_failure_rules::*;
use vstd::prelude::*;

verus! {

pub fn failure_order() {
    let event = 38u64;
    let complete = StartupFailure {
        scope_current: true, fence: Some(FailureAuthority::Current), row: Some(true),
        proof: Some(true), agent: Some(true), parents_pinned: Some(true),
        command_checked: true, projection_built: true, guarded: Some(FailureAuthority::Current),
        agent_written: true, worktree_written: true, event: Some(&event),
        command_settled: true, ended: None,
    };
    let guard = startup_failure_step(&StartupFailure { guarded: None, ..complete });
    let released = startup_failure_step(&complete);
    assert(guard is GuardWrite && released == StartupFailureStep::EndLease(&event)); // checks startup_failure_apply_rule with startup_failure_rules_client::failure_order in startup_failure_rules::startup_failure_keeps_the_fence_and_event_order
    let foreign = startup_failure_step(&StartupFailure { proof: Some(false), ..complete });
    assert(foreign == StartupFailureStep::Answer(FailureAuthority::Superseded));
    let moved = startup_failure_step(&StartupFailure {
        fence: Some(FailureAuthority::StaleFence), ..complete
    });
    assert(moved == StartupFailureStep::Answer(FailureAuthority::StaleFence));
    let no_event = startup_failure_step(&StartupFailure { event: None, ..complete });
    assert(no_event is AppendEvent);
}

}
