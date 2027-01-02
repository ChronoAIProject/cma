use cma_operation_runner::fenced_timeout::agent_cleanup_retry_rules::{
    cleanup_retry_custody, cleanup_retry_delay, cleanup_retry_metadata, CleanupAgentMetadata,
    CleanupRetryCustody, CleanupRetryDelay, CleanupRetryRead,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
};

#[test]
fn higher_cleanup_fence_wins_before_missing_lease() {
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "first".into(),
        0,
    )
    .unwrap();
    assert!(matches!(
        cleanup_retry_custody::<u64>(&lease, None),
        CleanupRetryCustody::Superseded
    ));
    assert!(matches!(
        cleanup_retry_custody(
            &lease,
            Some(CleanupRetryRead {
                agent: 11,
                fence: 2,
                lease: None
            })
        ),
        CleanupRetryCustody::StaleFence
    ));
    assert!(matches!(
        cleanup_retry_custody(&lease, Some(CleanupRetryRead { agent: 11, fence: 1, lease: Some(&lease) })),
        CleanupRetryCustody::CheckMetadata { agent: 11, lease: current } if current == &lease
    ));
}

#[test]
fn cleanup_metadata_requires_custody_beyond_the_sample() {
    let lease = ActiveOpLease::successor(
        None,
        "delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    let claimed = || CleanupAgentMetadata {
        status: AgentStatus::Deleting,
        revision: 6,
        sequence: 7,
        fence: 1,
        lease: Some(&lease),
    };
    let observed = || CleanupAgentMetadata {
        revision: 8,
        sequence: 9,
        ..claimed()
    };
    assert_eq!(
        cleanup_retry_metadata(claimed(), observed(), "worker", Some(4_999_999_999)),
        Some(&lease)
    );
    assert_eq!(
        cleanup_retry_metadata(claimed(), observed(), "worker", Some(5_000_000_000)),
        None
    );
    assert_eq!(
        cleanup_retry_metadata(claimed(), observed(), "worker", None),
        None
    );
}

#[test]
fn retry_floor_precedes_the_stop_cap() {
    assert_eq!(
        cleanup_retry_delay(MajorOpKind::StopAgent, true, 10_000_000_000),
        CleanupRetryDelay::RuntimeHoldMinimum,
    );
    assert_eq!(
        cleanup_retry_delay(MajorOpKind::StopAgent, false, 10_000_000_000),
        CleanupRetryDelay::StopMaximum,
    );
    assert_eq!(
        cleanup_retry_delay(MajorOpKind::DeleteAgent, false, 10_000_000_000),
        CleanupRetryDelay::Configured,
    );
}
