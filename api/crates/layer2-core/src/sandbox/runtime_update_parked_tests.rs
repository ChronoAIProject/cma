use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::{agent, NOW};
use super::runtime_update_lifecycle_tests::{image, pause, successor};
use super::runtime_update_test_support::native;
use super::store::{
    apply_image_rotation, SandboxImageRotationRequest, SandboxMaintenanceApplication,
    SandboxMaintenanceOutcome,
};
use super::*;

#[test]
fn paused_manual_update_admits_revive_only_for_exact_parked_child() {
    let mut parent = native();
    parent.lifecycle.runtime_generation_high_water = 4;
    parent.runtime.as_mut().unwrap().provision_generation = Some(4);
    parent.runtime.as_mut().unwrap().runtime_version = image('a');
    let target = image('b');
    pause(&mut parent);
    parent
        .request_runtime_update(target.clone(), false, NOW.into())
        .unwrap();
    let request = SandboxImageRotationRequest {
        sandbox_id: parent.id.clone(),
        requested_at: NOW.into(),
        expected_runtime_version: target.clone(),
    };
    let pause_lease = parent.operation_lease().unwrap();
    let mut child = agent("parked-agent", "retained-conversation", 1);
    child.status = AgentStatus::Paused;
    child.owner = parent.owner.clone();
    child.sandbox_id = parent.id.clone();
    child.conversation.runtime_generation = Some(4);
    let mut child_lease = pause_lease.clone();
    // Child fences are allocated independently of the parent fence.
    child_lease.op_fence += 17;
    child.hydrate_operation_lease(Some(child_lease.clone()));
    assert!(!runtime_update_agents_are_idle(std::slice::from_ref(
        &child
    )));

    for variant in 0..10 {
        let mut blocked = child.clone();
        let mut lease = child_lease.clone();
        match variant {
            0 => lease.op_id = "other-pause".into(),
            1 => lease.deadline_at_ms += 1,
            2 => lease.phase = OpExecPhase::FencingRollback,
            3 => {
                lease = lease
                    .take_over("other-member".into(), lease.lease_until_ms)
                    .unwrap();
            }
            4 => blocked.conversation.runtime_generation = Some(3),
            5 => blocked.work.cleanup_not_before = Some(NOW.into()),
            6 => {
                blocked.work.lease = Some(AgentWorkLease {
                    holder: "other-worker".into(),
                    fence: 1,
                    expires_at: NOW.into(),
                })
            }
            7 => blocked.conversation.runtime_generation = None,
            8 => blocked.conversation.runtime_generation = Some(u64::MAX),
            _ => blocked
                .conversation
                .queued_messages
                .push(QueuedAgentMessage::new(2, "pending".into(), NOW.into()).unwrap()),
        }
        blocked.hydrate_operation_lease(Some(lease));
        assert_eq!(
            apply_image_rotation(&parent, &[blocked], &request, |_| {
                panic!("unqualified child must leave parent custody unchanged")
            })
            .unwrap(),
            SandboxMaintenanceApplication::Complete(SandboxMaintenanceOutcome::NotEligible),
            "variant {variant}"
        );
    }

    // Three Agent restarts on this home advance the conversation independently.
    let mut restarted = child.clone();
    restarted.conversation.runtime_generation = Some(7);
    assert!(matches!(
        apply_image_rotation(&parent, &[restarted], &request, |kind| Ok(successor(&parent, kind))).unwrap(),
        SandboxMaintenanceApplication::Persist { sandbox, .. }
            if sandbox.status == SandboxStatus::Reviving
                && sandbox.pending_followup_update() == Some(target.as_str())
    ));
    let identity = SandboxRotationIdentity::capture(&parent, std::slice::from_ref(&child)).unwrap();
    let revive = successor(&parent, MajorOpKind::ReviveSandbox);
    let SandboxMaintenanceApplication::Persist {
        expected_revision,
        sandbox: next,
        event,
    } = apply_image_rotation(&parent, std::slice::from_ref(&child), &request, |kind| {
        assert_eq!(kind, MajorOpKind::ReviveSandbox);
        Ok(revive.clone())
    })
    .unwrap()
    else {
        panic!("the exact parked child must admit original-image Revive")
    };
    assert_eq!(expected_revision, parent.revision);
    assert_eq!(next.revision, parent.revision + 1);
    assert_eq!(next.status, SandboxStatus::Reviving);
    assert_eq!(next.in_flight_operation(), Some(&revive));
    assert_ne!(revive.op_id, pause_lease.op_id);
    assert_eq!(revive.op_fence, pause_lease.op_fence + 1);
    assert_eq!(next.pending_followup_update(), Some(target.as_str()));
    assert_eq!(next.lifecycle.home, parent.lifecycle.home);
    assert_eq!(
        next.retained_runtime_binding(),
        parent.retained_runtime_binding()
    );
    assert_eq!(child.operation_lease(), Some(&child_lease));
    assert!(identity.preserved_by(next.as_ref(), &[child]));
    assert_eq!(
        event,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );
}
