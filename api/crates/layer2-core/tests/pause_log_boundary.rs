use layer2_core::sandbox::store::pause_logs::{pause_log_successor, pause_log_tail};

#[test]
fn pause_log_tail_distinguishes_empty_mismatch_and_exact_tail() {
    assert_eq!(pause_log_tail(None, 0), Some(0));
    assert_eq!(pause_log_tail(None, 1), None);
    assert_eq!(pause_log_tail(Some(7), 7), Some(7));
    assert_eq!(pause_log_tail(Some(7), 6), None);
    assert_eq!(pause_log_tail(Some(7), 8), None);
    assert_eq!(pause_log_tail(Some(u64::MAX), u64::MAX), Some(u64::MAX));
    assert_eq!(pause_log_successor(0), Some(1));
    assert_eq!(pause_log_successor(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(pause_log_successor(u64::MAX), None);
}

#[test]
fn lifecycle_agent_write_requires_the_exact_next_revision() {
    use layer2_core::sandbox::store::lifecycle_write::{
        lifecycle_agent_revision, LifecycleWriteRefusal,
    };

    assert_eq!(lifecycle_agent_revision(Some(7), 7, 8), Ok(()));
    assert_eq!(
        lifecycle_agent_revision(Some(8), 7, 8),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(7), 7, 7),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(7), 7, 9),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(Some(u64::MAX - 1), u64::MAX - 1, u64::MAX),
        Ok(())
    );
    assert_eq!(
        lifecycle_agent_revision(Some(u64::MAX), u64::MAX, 0),
        Err(LifecycleWriteRefusal::Conflict)
    );
    assert_eq!(
        lifecycle_agent_revision(None, u64::MAX, 0),
        Err(LifecycleWriteRefusal::Missing)
    );
}

#[test]
fn pause_cohort_uses_only_newly_parked_agents() {
    use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
    use layer2_core::sandbox::store::pause_fences::{
        pause_cohort_agent, pause_cohort_starts,
        MemoryLifecycleWriteMode::{Numbered, Ordinary},
        PauseCohortAgent,
    };

    assert!(pause_cohort_starts(
        Numbered,
        SandboxStatus::Active,
        SandboxStatus::Pausing
    ));
    assert!(!pause_cohort_starts(
        Numbered,
        SandboxStatus::Paused,
        SandboxStatus::Pausing
    ));
    assert!(!pause_cohort_starts(
        Numbered,
        SandboxStatus::Pausing,
        SandboxStatus::Pausing
    ));
    assert!(!pause_cohort_starts(
        Ordinary,
        SandboxStatus::Active,
        SandboxStatus::Pausing
    ));
    assert_eq!(
        pause_cohort_agent(AgentStatus::Ready, AgentStatus::Paused, 7),
        PauseCohortAgent::Parked(8)
    );
    assert_eq!(
        pause_cohort_agent(AgentStatus::Paused, AgentStatus::Paused, u64::MAX),
        PauseCohortAgent::Unchanged
    );
    assert_eq!(
        pause_cohort_agent(AgentStatus::Ready, AgentStatus::Ready, u64::MAX),
        PauseCohortAgent::Unchanged
    );
    assert_eq!(
        pause_cohort_agent(AgentStatus::Working, AgentStatus::Paused, u64::MAX - 1),
        PauseCohortAgent::Parked(u64::MAX)
    );
    assert_eq!(
        pause_cohort_agent(AgentStatus::Ready, AgentStatus::Paused, u64::MAX),
        PauseCohortAgent::FenceOverflow
    );
}

#[test]
fn rollback_publication_requires_the_exact_cause_and_original_cohort() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_domain::status::SandboxStatus;
    use layer2_core::sandbox::store::pause_marker::{
        pause_rollback_cause_matches, pause_rollback_cohort_matches,
        pause_rollback_publication_source, PauseRollbackPublicationSource,
    };

    assert_eq!(
        pause_rollback_publication_source(SandboxStatus::Active, 8, 7),
        PauseRollbackPublicationSource::StaleFence
    );
    assert_eq!(
        pause_rollback_publication_source(SandboxStatus::Active, 7, 7),
        PauseRollbackPublicationSource::Replay
    );
    assert_eq!(
        pause_rollback_publication_source(SandboxStatus::Pausing, 6, 7),
        PauseRollbackPublicationSource::Stage
    );
    assert_eq!(
        pause_rollback_publication_source(SandboxStatus::Paused, 7, 7),
        PauseRollbackPublicationSource::Superseded
    );
    assert!(pause_rollback_cause_matches(
        Some(RollbackCause::Deadline),
        RollbackCause::Deadline
    ));
    assert!(!pause_rollback_cause_matches(
        Some(RollbackCause::Deadline),
        RollbackCause::EffectRefused
    ));
    assert!(!pause_rollback_cause_matches(None, RollbackCause::Deadline));
    assert!(pause_rollback_cohort_matches(("pause", 4), ("pause", 4)));
    assert!(!pause_rollback_cohort_matches(("other", 4), ("pause", 4)));
    assert!(!pause_rollback_cohort_matches(("pause", 5), ("pause", 4)));
}

#[test]
fn pause_roster_checks_only_agents_of_this_parent() {
    use layer2_core::sandbox::store::pause_child::{pause_roster_entry, PauseRosterEntry};

    assert_eq!(
        pause_roster_entry("p", "p", "one", "one"),
        PauseRosterEntry::Include
    );
    assert_eq!(
        pause_roster_entry("p", "p", "two", "one"),
        PauseRosterEntry::KeyMismatch
    );
    assert_eq!(
        pause_roster_entry("p", "p-other", "two", "one"),
        PauseRosterEntry::OutsideParent
    );
}

#[test]
fn pause_parking_guard_keeps_tail_and_fence_order() {
    use layer2_core::sandbox::store::pause_fences::{pause_parking_guard, PauseParkingGuard};

    assert_eq!(
        pause_parking_guard(None, 1, u64::MAX, 12),
        PauseParkingGuard::TailMismatch
    );
    assert_eq!(
        pause_parking_guard(Some(7), 7, 4, u64::MAX),
        PauseParkingGuard::FenceOverflow
    );
    assert_eq!(
        pause_parking_guard(None, 0, u64::MAX, 12),
        PauseParkingGuard::FenceOverflow
    );
    assert_eq!(
        pause_parking_guard(Some(7), 7, 4, 12),
        PauseParkingGuard::Stage {
            tail: 7,
            operation_fence: 5,
            work_fence: 13
        },
    );
}

#[test]
fn pause_parking_status_preserves_the_original_status() {
    use cma_sandbox_domain::status::AgentStatus::{Paused, Ready, Working};
    use layer2_core::sandbox::store::pause_fences::pause_parking_status;

    assert_eq!(pause_parking_status(Working), (Working, Paused));
    assert_eq!(pause_parking_status(Ready), (Ready, Paused));
}

#[test]
fn memory_publication_keeps_admitted_pause_custody() {
    use cma_operation_runner::fenced_timeout::revive_rules::ForwardPublication::{Pause, Revive};
    use layer2_core::sandbox::store::pause_fences::{
        memory_lifecycle_publication,
        MemoryLifecycleWriteMode::{Numbered, Ordinary},
    };

    assert!(memory_lifecycle_publication(Ordinary, false, Some(Pause)).is_none());
    assert!(matches!(
        memory_lifecycle_publication(Ordinary, true, Some(Pause)),
        Some(Pause)
    ));
    assert!(matches!(
        memory_lifecycle_publication(Numbered, false, Some(Revive)),
        Some(Revive)
    ));
    assert!(memory_lifecycle_publication(Ordinary, true, Some(Revive)).is_none());
    assert!(memory_lifecycle_publication(Numbered, true, None).is_none());
}
