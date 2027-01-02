use cma_core_store::create_rollback::prepared_startup::unpublished_prepared_startup;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_unpublished_prepared_startup(
    expected: &str, lease: &LeaseObservation<'_>, status: AgentStatus,
    stop: Option<&u64>, conversation: Option<&str>, generation: Option<u64>,
) {
    let original = LeaseObservation {
        id: expected, kind: MajorOpKind::StartAgent, fence: 1, owner: "holder",
        until_ms: 500, deadline_ms: 1_000, phase: OpExecPhase::Executing, origin: 1,
    };
    let stop_reason = 1u64;
    let any = unpublished_prepared_startup(expected, lease, status, stop, conversation, generation);
    let pristine = unpublished_prepared_startup::<u64>(expected, &original, AgentStatus::Starting, None, None, None);
    let ready = unpublished_prepared_startup::<u64>(expected, &original, AgentStatus::Ready, None, None, None);
    let stopped = unpublished_prepared_startup(expected, &original, AgentStatus::Starting, Some(&stop_reason), None, None);
    let opened = unpublished_prepared_startup::<u64>(expected, &original, AgentStatus::Starting, None, Some("open"), None);
    let bound = unpublished_prepared_startup::<u64>(expected, &original, AgentStatus::Starting, None, None, Some(1));
    let takeover = unpublished_prepared_startup::<u64>(expected, &LeaseObservation { fence: 2, ..original }, AgentStatus::Starting, None, None, None);
    let ghost exact = lease.id@ == expected@ && lease.fence == 1 && lease.origin == 1
        && (lease.kind is StartAgent) && (lease.phase is Executing) && (status is Starting)
        && stop is None && conversation is None && generation is None;
    assert((any <==> exact) && pristine && !ready && !stopped && !opened && !bound && !takeover); // checks unpublished_prepared_startup_result with prepared_startup_client::check_unpublished_prepared_startup in prepared_startup::only_the_original_unopened_start_can_publish_ready
}

}
