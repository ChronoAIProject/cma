use cma_operation_runner::fenced_timeout::agent_cleanup_retry_rules::{
    cleanup_retry_custody, cleanup_retry_delay, cleanup_retry_metadata, CleanupAgentMetadata,
    CleanupRetryCustody, CleanupRetryRead,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_cleanup_retry_custody(lease: &ActiveOpLease) {
    let admitted_fence = lease.observe().fence;
    let exact = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 11u64, fence: admitted_fence, lease: Some(lease),
    }));
    let missing = cleanup_retry_custody::<u64>(lease, None);
    let later = if admitted_fence == u64::MAX { admitted_fence } else { admitted_fence + 1 };
    let moved = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 12u64, fence: later, lease: None,
    }));
    assert((exact matches CleanupRetryCustody::CheckMetadata { agent, lease: current } && agent == 11 && *current == *lease) && missing is Superseded && (later > admitted_fence ==> moved is StaleFence)); // checks cleanup_retry_custody_result with agent_cleanup_retry_client::check_cleanup_retry_custody in agent_cleanup_retry::higher_cleanup_fence_wins_before_missing_lease
}

pub fn check_cleanup_retry_metadata() {
    proof { reveal_strlit("delete"); reveal_strlit("worker"); }
    let admitted = ActiveOpLease::successor(
        None, String::from("delete"), MajorOpKind::DeleteAgent, String::from("worker"), 0,
    );
    assert(admitted is Some);
    let Some(lease) = admitted else { return; };
    let at_equal = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 1, lease: Some(&lease) },
        "worker", Some(5_000_000_000),
    );
    let live = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 1, lease: Some(&lease) },
        "worker", Some(4_999_999_999),
    );
    assert(at_equal is None && (live matches Some(original) && *original == lease)); // checks cleanup_retry_metadata_result with agent_cleanup_retry_client::check_cleanup_retry_metadata in agent_cleanup_retry::cleanup_metadata_requires_custody_beyond_the_sample
}

pub fn check_cleanup_retry_delay() {
    let held_stop = cleanup_retry_delay(MajorOpKind::StopAgent, true, 10_000_000_000);
    let ordinary_stop = cleanup_retry_delay(MajorOpKind::StopAgent, false, 10_000_000_000);
    let ordinary_delete = cleanup_retry_delay(MajorOpKind::DeleteAgent, false, 10_000_000_000);
    assert(held_stop is RuntimeHoldMinimum && ordinary_stop is StopMaximum && ordinary_delete is Configured); // checks cleanup_retry_delay_result with agent_cleanup_retry_client::check_cleanup_retry_delay in agent_cleanup_retry::retry_floor_precedes_the_stop_cap
}

}
