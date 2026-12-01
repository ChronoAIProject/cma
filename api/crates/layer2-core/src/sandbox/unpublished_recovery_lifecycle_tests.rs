use super::*;
use crate::sandbox::lifecycle::OpExecPhase;
use crate::sandbox::runtime_update_lifecycle_tests::successor;
use crate::sandbox::{
    next_replacement_runtime_generation, RuntimeBinding, SandboxRecoveryPause, SandboxStatus,
};

fn assert_readback(value: &Sandbox) {
    value.validate().unwrap();
    let bytes = serde_json::to_vec(value).unwrap();
    let mut restored: Sandbox = serde_json::from_slice(&bytes).unwrap();
    restored.hydrate_operation_lease(value.operation_lease().cloned());
    restored.lifecycle.rollback_image = value.lifecycle.rollback_image.clone();
    assert_eq!(&restored, value);
}

fn reach_reopen(value: &mut Sandbox) {
    if value.lifecycle.unpublished_recovery.is_some() {
        let receipt = quiescence(value);
        let lease = value.in_flight_operation().unwrap().clone();
        let before = value.clone();
        assert!(value
            .complete_unpublished_runtime_quiescence(
                receipt.clone(),
                &lease.owner_member,
                lease.op_fence + 1,
                NOW.into()
            )
            .is_err());
        assert_eq!(*value, before);
        value
            .complete_unpublished_runtime_quiescence(
                receipt,
                &lease.owner_member,
                lease.op_fence,
                NOW.into(),
            )
            .unwrap();
        assert_readback(value);
    }
    publish_reopen_binding(value);
}

pub(super) fn publish_reopen_binding(value: &mut Sandbox) {
    value.require_unpublished_runtime_quiescence().unwrap();
    value
        .retained_home_recovery()
        .unwrap()
        .validate_for(value)
        .unwrap();
    let original = value.lifecycle.suspended_runtime.as_ref().unwrap();
    let generation =
        next_replacement_runtime_generation(value.lifecycle.runtime_generation_high_water, &[])
            .unwrap();
    let binding = RuntimeBinding {
        runtime_id: original.runtime_id.clone(),
        runtime_version: value
            .admitted_runtime_update_target()
            .unwrap_or(&original.runtime_version)
            .into(),
        provision_generation: Some(generation),
        boot_id: Some(format!("{generation:032x}")),
        bound_at: NOW.into(),
    };
    let mut wrong_boot = binding.clone();
    wrong_boot.boot_id.clone_from(&original.boot_id);
    assert!(value.validate_resumed_binding(&wrong_boot).is_err());
    value.validate_resumed_binding(&binding).unwrap();

    // Project the verified successor binding returned by the provider. The
    // authorization and receipt are checked separately before this projection.
    let mut next = value.clone();
    next.lifecycle.runtime_generation_high_water = generation;
    next.lifecycle.suspended_runtime = None;
    next.lifecycle.runtime_provision = None;
    next.lifecycle.unpublished_recovery = None;
    next.runtime = Some(binding);
    next.revision += 1;
    value.validate_runtime_generation_successor(&next).unwrap();
    assert_readback(&next);
    *value = next;
}

fn finish(value: &mut Sandbox) {
    let before = value.clone();
    let lease = before.in_flight_operation().unwrap();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let resume_pause = value
        .lifecycle
        .home_recovery
        .as_ref()
        .and_then(|source| source.resume_pause.clone());

    value.complete_runtime_update_publication(NOW).unwrap();
    value.lifecycle.home_recovery = None;
    value.lifecycle.rollback_image = None;
    value.lifecycle.unpublished_recovery_attempted = false;
    value.lifecycle.paused_notice = None;
    value
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    before.validate_runtime_generation_successor(value).unwrap();
    assert_eq!(value.operation_lease(), Some(lease));
    assert!(value.in_flight_operation().is_none());
    value.validate().unwrap();

    if let Some(pause) = resume_pause {
        let pause_lease = successor(value, MajorOpKind::PauseSandbox);
        value
            .begin_pause(NOW.into(), pause.notice, pause_lease)
            .unwrap();
    }
}

fn publish_suspension(value: &mut Sandbox) {
    let lease = value.in_flight_operation().unwrap().clone();
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let runtime = value.runtime.take().unwrap();
    assert_eq!(
        runtime.provision_generation,
        Some(value.retained_home_recovery().unwrap().source_generation)
    );
    value.lifecycle.suspended_runtime = Some(Box::new(runtime));
    value
        .transition(SandboxStatus::Paused, NOW.into(), None)
        .unwrap();
    assert_eq!(value.operation_lease(), Some(&lease));
    assert!(value.in_flight_operation().is_none());
    value.validate().unwrap();
}

#[test]
fn terminal_only_recovery_finishes_without_reopening_deleted_agents() {
    let held = history::terminal_snapshot();
    let requested = request(held.clone());
    let original_agents = held.agents.clone();
    let mut value =
        apply_unpublished_runtime_recovery(&held, &requested, recovery_successor(&held.sandbox))
            .unwrap()
            .sandbox;
    let receipt = quiescence(&value);
    assert!(receipt.conversations.is_empty());
    reach_reopen(&mut value);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(
        value.runtime.as_ref().unwrap().provision_generation,
        Some(4)
    );
    assert_eq!(value.lifecycle.home, held.sandbox.lifecycle.home);
    assert_eq!(requested.snapshot.agents, original_agents);
    assert!(requested
        .snapshot
        .agents
        .iter()
        .all(|agent| agent.status == AgentStatus::Deleted));
}

#[test]
fn recovery_publication_allows_future_pause_manual_update_and_retirement() {
    let mut value = admitted();
    let home = value.lifecycle.home.clone();
    let profile = value.profile.clone();
    let original_conversations = value
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .unwrap()
        .proof
        .conversations
        .clone();
    let receipt = quiescence(&value);
    assert_eq!(receipt.conversations.len(), original_conversations.len());
    for (actual, expected) in receipt.conversations.iter().zip(&original_conversations) {
        assert_eq!(actual.agent_id, expected.agent_id);
        assert_eq!(actual.conversation_id, expected.conversation_id);
    }
    reach_reopen(&mut value);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(
        value.runtime.as_ref().unwrap().provision_generation,
        Some(3)
    );
    assert_eq!(value.runtime.as_ref().unwrap().runtime_version, "image-v3");
    assert_eq!(value.lifecycle.home, home);
    assert_eq!(value.profile, profile);
    assert!(value.lifecycle.unpublished_recovery.is_none());
    assert!(!value.lifecycle.unpublished_recovery_attempted);
    assert!(value.in_flight_operation().is_none());
    assert!(value
        .runtime_update_request()
        .unwrap()
        .completed_at
        .is_some());
    let mut paused = value.clone();
    let pause = successor(&paused, MajorOpKind::PauseSandbox);
    paused.begin_pause(NOW.into(), None, pause).unwrap();
    publish_suspension(&mut paused);
    assert_eq!(paused.status, SandboxStatus::Paused);
    let mut update = value.clone();
    update
        .request_runtime_update("image-v4".into(), false, NOW.into())
        .unwrap();
    let rotation = successor(&update, MajorOpKind::UpdateSandboxImage);
    update
        .begin_image_rotation("image-v4".into(), NOW.into(), rotation)
        .unwrap();
    update.validate().unwrap();
    let retirement = successor(&value, MajorOpKind::RetireSandbox);
    value.begin_retirement(NOW.into(), retirement).unwrap();
    assert_eq!(value.status, SandboxStatus::Retiring);
    assert!(value.lifecycle.unpublished_recovery.is_none());
}

#[test]
fn lost_replacement_preserves_incident_bound_and_recovers_without_reusing_old_quiescence() {
    let mut value = admitted();
    reach_reopen(&mut value);
    assert!(value.lifecycle.unpublished_recovery.is_none());
    assert!(value.lifecycle.unpublished_recovery_attempted);
    let original_agents = snapshot(true).agents;
    value
        .recover_runtime_loss(&original_agents, true, NOW.into())
        .unwrap();
    assert!(value.lifecycle.unpublished_recovery.is_none());
    assert!(value.lifecycle.unpublished_recovery_attempted);
    assert_eq!(value.retained_home_recovery().unwrap().source_generation, 3);
    reach_reopen(&mut value);
    assert_eq!(
        value.runtime.as_ref().unwrap().provision_generation,
        Some(4)
    );
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert!(!value.lifecycle.unpublished_recovery_attempted);
}

#[test]
fn unresolved_recovery_allows_explicit_retry_but_cannot_admit_another_automatic_generation() {
    let mut value = admitted();
    reach_reopen(&mut value);
    let mut erased_incident = value.clone();
    erased_incident.lifecycle.unpublished_recovery_attempted = false;
    assert!(value
        .validate_unpublished_recovery_save(&erased_incident)
        .is_err());
    let lease = value.in_flight_operation().unwrap().clone();
    value
        .park_failed_runtime_update(failure("restore_failed"), &lease, NOW.into())
        .unwrap();
    assert_eq!(
        value.in_flight_operation().unwrap().phase,
        OpExecPhase::FencingRollback
    );
    value.work.attempts = 1;
    let mut held = snapshot(true);
    held.sandbox = value;
    held.validate().unwrap();
    let mut requested = request(held.clone());
    requested.automatic = true;
    assert!(apply_unpublished_runtime_recovery(
        &held,
        &requested,
        recovery_successor(&held.sandbox)
    )
    .is_err());
    requested.automatic = false;
    let retried =
        apply_unpublished_runtime_recovery(&held, &requested, recovery_successor(&held.sandbox))
            .unwrap();
    assert!(retried.sandbox.lifecycle.unpublished_recovery_attempted);
    let mut renewed = retried.sandbox;
    reach_reopen(&mut renewed);
    let lease = renewed.in_flight_operation().unwrap().clone();
    renewed
        .park_failed_runtime_update(failure("terminal_validation"), &lease, NOW.into())
        .unwrap();
    let rollback = renewed.in_flight_operation().unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_id, lease.op_id);
    assert_eq!(rollback.op_fence, lease.op_fence);
    assert_eq!(rollback.deadline_at_ms, lease.deadline_at_ms);
    renewed.work.attempts = 1;
    assert!(renewed.work.lease.is_none());
    assert!(renewed.lifecycle.unpublished_recovery_attempted);
    assert_eq!(
        renewed
            .runtime_update_request()
            .unwrap()
            .failure
            .as_ref()
            .unwrap()
            .class,
        "terminal_validation"
    );
    let mut parked_again = snapshot(true);
    parked_again.sandbox = renewed;
    parked_again.validate().unwrap();
    let mut automatic = request(parked_again.clone());
    automatic.automatic = true;
    assert!(apply_unpublished_runtime_recovery(
        &parked_again,
        &automatic,
        recovery_successor(&parked_again.sandbox)
    )
    .is_err());
    let mut bypass = held.sandbox.clone();
    bypass.lifecycle.unpublished_recovery_attempted = false;
    assert!(held
        .sandbox
        .validate_runtime_generation_successor(&bypass)
        .is_err());
    let mut first = request(snapshot(true));
    first.automatic = true;
    assert!(
        apply_unpublished_runtime_recovery(
            &first.snapshot,
            &first,
            recovery_successor(&first.snapshot.sandbox)
        )
        .is_err(),
        "automatic target cannot change"
    );
}

#[test]
fn recovered_runtime_can_return_to_original_pause_and_retire_before_quiescence() {
    let mut held = stalled::stalled_reopen(true);
    held.sandbox.lifecycle.interruption = Some(crate::sandbox::SandboxInterruption {
        cause: crate::sandbox::SandboxInterruptionCause::RuntimeRestarted,
        detected_at: NOW.into(),
        memory_limit_mib: held.sandbox.profile.content.memory_mib,
    });
    let pause = SandboxRecoveryPause {
        notice: Some("Paused by you.".into()),
    };
    held.sandbox
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .resume_pause = Some(pause.clone());
    held.validate().unwrap();
    let mut value = apply_unpublished_runtime_recovery(
        &held,
        &request(held.clone()),
        recovery_successor(&held.sandbox),
    )
    .unwrap()
    .sandbox;
    assert_eq!(
        value.retained_home_recovery().unwrap().resume_pause,
        Some(pause)
    );
    reach_reopen(&mut value);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Pausing);
    assert!(value.lifecycle.unpublished_recovery.is_none());
    let pause = value.in_flight_operation().unwrap();
    assert_eq!(pause.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pause.phase, OpExecPhase::Executing);
    assert_eq!(
        value.lifecycle.paused_notice.as_deref(),
        Some("Paused by you.")
    );
    publish_suspension(&mut value);
    assert_eq!(value.status, SandboxStatus::Paused);
    let mut retiring = admitted();
    let retirement = successor(&retiring, MajorOpKind::RetireSandbox);
    retiring.begin_retirement(NOW.into(), retirement).unwrap();
    assert!(retiring.lifecycle.unpublished_recovery.is_none());
    retiring.validate().unwrap();
}

#[test]
fn receipt_only_transition_requires_exact_durable_audit_event() {
    use crate::sandbox::store::{
        validate_lifecycle_mutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
        SandboxMutationGuard,
    };
    let mut value = admitted();
    let lease = value.in_flight_operation().unwrap().clone();
    let before = value.clone();
    let receipt = quiescence(&value);
    value
        .complete_unpublished_runtime_quiescence(
            receipt.clone(),
            &lease.owner_member,
            lease.op_fence,
            NOW.into(),
        )
        .unwrap();
    let mut mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&before),
        sandbox: value,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: NOW.into(),
        events: Vec::new(),
    };
    assert!(validate_lifecycle_mutation(&before, &[], &mutation).is_err());
    mutation.events.insert(
        0,
        SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(receipt.clone()),
        },
    );
    validate_lifecycle_mutation(&before, &[], &mutation).unwrap();
    let SandboxEventKind::RuntimeRecoveryQuiesced { receipt: stored } = &mut mutation.events[0]
    else {
        panic!()
    };
    stored.provider_plan_sha256 = "f".repeat(64);
    assert!(validate_lifecycle_mutation(&before, &[], &mutation).is_err());
}
