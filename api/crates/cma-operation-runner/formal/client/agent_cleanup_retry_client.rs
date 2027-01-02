use cma_operation_runner::fenced_timeout::agent_cleanup_retry_rules::{
    cleanup_retry_custody, cleanup_retry_delay, cleanup_retry_metadata, CleanupAgentMetadata,
    CleanupRetryCustody, CleanupRetryRead,
};
use cma_sandbox_domain::{
    lease::{lease_facts, ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_cleanup_retry_custody(lease: &ActiveOpLease, foreign_id: String, foreign_owner: String)
    requires foreign_id@ == "different"@, foreign_owner@ == "runner"@,
{
    let admitted_fence = lease.observe().fence;
    let exact = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 11u64, fence: admitted_fence, lease: Some(lease),
    }));
    let missing = cleanup_retry_custody::<u64>(lease, None);
    let no_lease = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 12u64, fence: admitted_fence, lease: None,
    }));
    proof { reveal_strlit("different"); reveal_strlit("runner"); }
    let foreign = ActiveOpLease::successor(
        None, foreign_id, MajorOpKind::DeleteAgent, foreign_owner, 0,
    );
    assert(foreign is Some);
    let Some(foreign) = foreign else { return; };
    assert(lease_facts(&foreign).0 == "different"@);
    let different = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 12u64, fence: admitted_fence, lease: Some(&foreign),
    }));
    let later = if admitted_fence == u64::MAX { admitted_fence } else { admitted_fence + 1 };
    let moved = cleanup_retry_custody(lease, Some(CleanupRetryRead {
        agent: 12u64, fence: later, lease: None,
    }));
    assert((exact matches CleanupRetryCustody::CheckMetadata { agent, lease: current } && agent == 11 && *current == *lease) && missing is Superseded && no_lease is Superseded && (lease_facts(lease).0 != "different"@ ==> different is Superseded) && (later > admitted_fence ==> moved is StaleFence)); // checks cleanup_retry_custody_result with agent_cleanup_retry_client::check_cleanup_retry_custody in agent_cleanup_retry::higher_cleanup_fence_wins_before_missing_lease
}

pub fn check_cleanup_retry_metadata(delete_id: String, delete_member: String, stop_id: String, stop_member: String)
    requires delete_id@ == "delete"@, delete_member@ == "worker"@,
        stop_id@ == "stop"@, stop_member@ == "worker"@,
{
    proof { reveal_strlit("delete"); reveal_strlit("worker"); reveal_strlit("stop"); reveal_strlit("other"); }
    let admitted = ActiveOpLease::successor(
        None, delete_id, MajorOpKind::DeleteAgent, delete_member, 0,
    );
    assert(admitted is Some);
    let Some(lease) = admitted else { return; };
    let ghost deletion = lease_facts(&lease);
    assert(deletion.1 is DeleteAgent && deletion.2 == 1 && deletion.4 == "worker"@ && deletion.5 == 5_000 && deletion.7 is Executing);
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
    let stopped = ActiveOpLease::successor(
        None, stop_id, MajorOpKind::StopAgent, stop_member, 0,
    );
    assert(stopped is Some);
    let Some(stopped) = stopped else { return; };
    let ghost stopping = lease_facts(&stopped);
    assert(stopping.1 is StopAgent && stopping.2 == 1 && stopping.4 == "worker"@ && stopping.5 == 5_000 && stopping.7 is Executing);
    let stop_retry = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Stopping, revision: 6, sequence: 7, fence: 1, lease: Some(&stopped) },
        CleanupAgentMetadata { status: AgentStatus::Stopping, revision: 8, sequence: 9, fence: 1, lease: Some(&stopped) },
        "worker", Some(4_999_999_999),
    );
    let missing_time = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 1, lease: Some(&lease) },
        "worker", None,
    );
    let stale_revision = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 5, sequence: 9, fence: 1, lease: Some(&lease) },
        "worker", Some(4_999_999_999),
    );
    let stale_sequence = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 6, fence: 1, lease: Some(&lease) },
        "worker", Some(4_999_999_999),
    );
    let wrong_holder = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 1, lease: Some(&lease) },
        "other", Some(4_999_999_999),
    );
    let wrong_fence = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&lease) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 2, lease: Some(&lease) },
        "worker", Some(4_999_999_999),
    );
    let wrong_kind = cleanup_retry_metadata(
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 6, sequence: 7, fence: 1, lease: Some(&stopped) },
        CleanupAgentMetadata { status: AgentStatus::Deleting, revision: 8, sequence: 9, fence: 1, lease: Some(&stopped) },
        "worker", Some(4_999_999_999),
    );
    assert(at_equal is None && (live matches Some(original) && *original == lease) && (stop_retry matches Some(original) && *original == stopped) && missing_time is None && stale_revision is None && stale_sequence is None && wrong_holder is None && wrong_fence is None && wrong_kind is None); // checks cleanup_retry_metadata_result with agent_cleanup_retry_client::check_cleanup_retry_metadata in agent_cleanup_retry::cleanup_metadata_requires_custody_beyond_the_sample
}

pub fn check_cleanup_retry_delay() {
    let held_stop = cleanup_retry_delay(MajorOpKind::StopAgent, true, 10_000_000_000);
    let ordinary_stop = cleanup_retry_delay(MajorOpKind::StopAgent, false, 10_000_000_000);
    let ordinary_delete = cleanup_retry_delay(MajorOpKind::DeleteAgent, false, 10_000_000_000);
    let at_floor = cleanup_retry_delay(MajorOpKind::StopAgent, true, 30_000_000_000);
    let above_floor = cleanup_retry_delay(MajorOpKind::StopAgent, true, 30_000_000_001);
    let at_cap = cleanup_retry_delay(MajorOpKind::StopAgent, false, 1_000_000_000);
    let below_cap = cleanup_retry_delay(MajorOpKind::StopAgent, false, 999_999_999);
    assert(held_stop is RuntimeHoldMinimum && ordinary_stop is StopMaximum && ordinary_delete is Configured && at_floor is Configured && above_floor is Configured && at_cap is Configured && below_cap is Configured); // checks cleanup_retry_delay_result with agent_cleanup_retry_client::check_cleanup_retry_delay in agent_cleanup_retry::retry_floor_precedes_the_stop_cap
}

}
