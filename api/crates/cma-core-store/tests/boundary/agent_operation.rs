use cma_core_store::sandbox_storage::agent_operation::rules::{
    agent_work_pending, child_admission, fence_only_envelope, first_child_fence,
    revive_admission_time, settled_child_lease, stored_operation_fence, ChildAdmission,
    ObservedLease,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};

const REVIVE: ObservedLease<'static> = ObservedLease {
    operation: "revive",
    kind: MajorOpKind::ReviveSandbox,
    phase: OpExecPhase::Executing,
    fence: 9,
};

#[test]
fn only_the_own_or_abandoned_child_lease_passes() {
    let own = ObservedLease { fence: 4, ..REVIVE };
    let former = ObservedLease {
        operation: "former",
        ..own
    };
    let foreign = ObservedLease {
        operation: "foreign",
        ..own
    };
    let pausing = |lease| ObservedLease {
        kind: MajorOpKind::PauseSandbox,
        ..lease
    };
    let fencing = |lease| ObservedLease {
        phase: OpExecPhase::FencingRollback,
        ..lease
    };
    let admit = |live, abandoned| child_admission(REVIVE, live, 4, abandoned);
    assert_eq!(admit(None, None), ChildAdmission::Admit);
    assert_eq!(admit(Some(own), None), ChildAdmission::Reuse);
    assert_eq!(admit(Some(former), Some(former)), ChildAdmission::Admit);
    // The abandoned lease names the operation. Its own phase and fence may have moved on.
    assert_eq!(
        admit(
            Some(former),
            Some(fencing(ObservedLease { fence: 7, ..former }))
        ),
        ChildAdmission::Admit
    );
    for abandoned in [None, Some(foreign), Some(own), Some(pausing(former))] {
        assert_eq!(admit(Some(former), abandoned), ChildAdmission::Refuse);
    }
    for live in [
        pausing(own),
        fencing(own),
        ObservedLease { fence: 3, ..own },
        ObservedLease { fence: 5, ..former },
        pausing(former),
    ] {
        assert_eq!(admit(Some(live), Some(live)), ChildAdmission::Refuse);
    }
    for parent in [pausing(REVIVE), fencing(REVIVE)] {
        for live in [None, Some(own), Some(former), Some(pausing(own))] {
            assert_eq!(
                child_admission(parent, live, 4, Some(former)),
                ChildAdmission::Refuse
            );
        }
    }
}

#[test]
fn the_admission_time_keeps_the_whole_limit() {
    assert_eq!(revive_admission_time(900, 600), Some(300));
    assert_eq!(revive_admission_time(100, 600), Some(-500));
    assert_eq!(revive_admission_time(i64::MIN, 1), None);
    assert_eq!(revive_admission_time(i64::MAX, i64::MAX as u128), Some(0));
    assert_eq!(revive_admission_time(i64::MAX, i64::MAX as u128 + 1), None);
}

#[test]
fn the_first_fence_stays_inside_the_stored_width() {
    assert_eq!(first_child_fence(0), Some(1));
    assert_eq!(
        first_child_fence(i64::MAX as u64 - 1),
        Some(i64::MAX as u64)
    );
    assert_eq!(first_child_fence(i64::MAX as u64), None);
    assert_eq!(first_child_fence(u64::MAX), None);
}

#[test]
fn only_a_positive_stored_fence_counts() {
    assert_eq!(stored_operation_fence(Some(4)), Some(4));
    assert_eq!(
        stored_operation_fence(Some(i64::MAX)),
        Some(i64::MAX as u64)
    );
    for stored in [None, Some(0), Some(-1), Some(i64::MIN)] {
        assert_eq!(stored_operation_fence(stored), None);
    }
}

#[test]
fn a_lease_settles_only_at_its_own_operation_and_fence() {
    assert!(settled_child_lease(Some("revive"), Some(5), "revive", 5));
    assert!(!settled_child_lease(Some("revive"), Some(5), "revive", 6));
    assert!(!settled_child_lease(Some("former"), Some(5), "revive", 5));
    assert!(!settled_child_lease(None, Some(5), "revive", 5));
    assert!(!settled_child_lease(Some("revive"), None, "revive", 5));
    assert!(fence_only_envelope(1));
    assert!(!fence_only_envelope(0) && !fence_only_envelope(8));
}

#[test]
fn changing_agents_and_skills_with_an_origin_have_work() {
    for status in [
        AgentStatus::Starting,
        AgentStatus::Stopping,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
    ] {
        assert!(agent_work_pending(status, false));
    }
    assert!(agent_work_pending(AgentStatus::Ready, true));
    assert!(!agent_work_pending(AgentStatus::Ready, false));
    for status in [
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopped,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        assert!(!agent_work_pending(status, true));
    }
}
