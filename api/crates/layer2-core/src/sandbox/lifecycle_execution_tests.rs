use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::{checkpoint, retained_launch_home, sandbox, NOW};
use super::lifecycle_tests::lease;
use super::runtime_update_test_support::native;
use super::store::{
    validate_lifecycle_mutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxMutationGuard,
};
use super::*;

const LATER: &str = "2026-09-05T00:30:02Z";
const RETRY_AT: &str = "2026-09-05T00:30:03Z";

#[test]
fn retained_home_pause_skips_checkpoint_capture_and_keeps_pv_recovery_authority() {
    let mut value = sandbox();
    let notice = "Sandbox paused.";
    seed_pause(&mut value, Some(notice.into()));
    let admitted = active_lease(&value, MajorOpKind::PauseSandbox);
    let original = value.runtime.clone().unwrap();
    let home = value.retained_home_recovery().cloned().unwrap();
    assert_eq!(
        home.source_generation,
        original.provision_generation.unwrap()
    );
    assert!(value.lifecycle.checkpoint_capture.is_none());
    assert!(value.lifecycle.checkpoints.latest.is_none());

    let revision = value.revision;
    value
        .complete_lifecycle_runtime_suspension(
            &admitted.owner_member,
            admitted.op_fence,
            LATER.into(),
        )
        .unwrap();

    assert_eq!(value.status, SandboxStatus::Paused);
    assert!(value.runtime.is_none());
    assert_eq!(
        value.lifecycle.suspended_runtime.as_deref(),
        Some(&original)
    );
    assert_eq!(value.retained_home_recovery(), Some(&home));
    assert_eq!(value.lifecycle.paused_notice.as_deref(), Some(notice));
    assert!(value.lifecycle.checkpoint_capture.is_none());
    assert!(value.lifecycle.checkpoints.latest.is_none());
    assert_published(&value, revision, &admitted);
}

#[test]
fn a_mutation_guard_accepts_only_the_captured_sandbox_or_its_extended_lease() {
    let mut stored = native();
    seed_pause(&mut stored, None);
    let first = active_lease(&stored, MajorOpKind::PauseSandbox);
    let guard = SandboxMutationGuard::capture(&stored);
    assert!(guard.matches(&stored));

    let holding = |lease: Option<ActiveOpLease>| {
        let mut next = stored.clone();
        next.hydrate_operation_lease(lease);
        next
    };
    let before_expiry = first.lease_until_ms - 1_000;
    let extended = holding(first.renew(before_expiry));
    assert_ne!(extended, stored);
    assert!(guard.matches(&extended));
    assert!(!SandboxMutationGuard::capture(&extended).matches(&stored));
    let replaced = first.take_over("replacement-member".into(), before_expiry);
    assert!(replaced.is_some());
    assert!(!guard.matches(&holding(replaced)));
    assert!(!guard.matches(&holding(None)));

    let edits: [fn(&mut Sandbox); 7] = [
        |next| next.id = crate::ids::SandboxId("sbx_other".into()),
        |next| next.runtime.as_mut().unwrap().boot_id = Some("other-boot".into()),
        |next| next.owner = crate::ids::SubjectId::new("other-owner"),
        |next| next.revision += 1,
        |next| next.status = SandboxStatus::Active,
        |next| next.runtime = None,
        |next| next.lifecycle.checkpoint_epoch_high_water += 1,
    ];
    for (index, edit) in edits.iter().enumerate() {
        let mut next = stored.clone();
        edit(&mut next);
        assert!(!guard.matches(&next), "edit {index}");
    }
}

#[test]
fn pause_publication_rejects_displaced_custody_and_settles_once() {
    let mut value = native();
    let history = checkpoint(1, NOW);
    value.lifecycle.checkpoints.latest = Some(history.clone());
    seed_pause(&mut value, None);
    let old_claim = active_lease(&value, MajorOpKind::PauseSandbox);
    let current_claim = old_claim
        .take_over(
            "replacement-member".into(),
            old_claim.lease_until_ms - 5_000,
        )
        .unwrap();
    value.hydrate_operation_lease(Some(current_claim.clone()));
    let current = value.clone();

    assert!(value
        .complete_lifecycle_runtime_suspension(
            &old_claim.owner_member,
            old_claim.op_fence,
            LATER.into()
        )
        .is_err());
    assert_eq!(value, current);
    assert_eq!(
        current_claim.effect_keys(value.id.as_str()),
        old_claim.effect_keys(value.id.as_str())
    );
    assert_eq!(current_claim.deadline_at_ms, old_claim.deadline_at_ms);

    value
        .complete_lifecycle_runtime_suspension(
            &current_claim.owner_member,
            current_claim.op_fence,
            LATER.into(),
        )
        .unwrap();
    assert_eq!(value.status, SandboxStatus::Paused);
    assert_eq!(value.runtime, None);
    assert_eq!(
        value.lifecycle.suspended_runtime.as_deref(),
        current.runtime.as_ref()
    );
    assert_eq!(value.lifecycle.checkpoints.latest, Some(history));
    assert_published(&value, current.revision, &current_claim);

    let settled = value.clone();
    assert!(value
        .complete_lifecycle_runtime_suspension(
            &current_claim.owner_member,
            current_claim.op_fence,
            LATER.into()
        )
        .is_err());
    assert_eq!(value, settled);
}

#[test]
fn revive_verifies_home_and_publishes_only_the_reserved_same_image_successor() {
    let mut value = paused();
    value.lifecycle.paused_notice = Some("Sandbox paused.".into());
    seed_revive(&mut value);
    let admitted = active_lease(&value, MajorOpKind::ReviveSandbox);
    let home = value.retained_home_recovery().cloned().unwrap();
    let source = value.lifecycle.suspended_runtime.clone().unwrap();
    let before = value.clone();
    let mut foreign_home = home.clone();
    foreign_home.home_identity = "different-home".into();
    assert!(value.verify_revive_home(&foreign_home, &admitted).is_err());
    let mut foreign_lease = admitted.clone();
    foreign_lease.op_fence += 1;
    assert!(value.verify_revive_home(&home, &foreign_lease).is_err());
    value.verify_revive_home(&home, &admitted).unwrap();
    assert_eq!(value, before);
    assert!(value.runtime.is_none());

    let revision = value.revision;
    let generation = value
        .reserve_lifecycle_runtime_generation(
            2,
            &admitted.owner_member,
            admitted.op_fence,
            LATER.into(),
        )
        .unwrap();
    assert_eq!(generation, 2);
    assert_eq!(
        value.lifecycle.runtime_provision,
        Some(SandboxRuntimeProvisionReservation {
            operation_id: admitted.op_id.clone(),
            generation,
        })
    );
    assert_eq!(value.status, SandboxStatus::Reviving);
    assert_eq!(value.in_flight_operation(), Some(&admitted));
    assert!(value.runtime.is_none());
    assert_eq!(value.revision, revision + 1);

    let successor = successor_runtime(&source, &source.runtime_version);
    let before = value.clone();
    assert!(value
        .publish_same_image_revival(&foreign_lease, successor.clone(), LATER.into())
        .is_err());
    assert_eq!(value, before);
    let mut wrong_boot = successor.clone();
    wrong_boot.boot_id = source.boot_id.clone();
    let mut wrong_image = successor.clone();
    wrong_image.runtime_version = "image-wrong".into();
    let mut wrong_generation = successor.clone();
    wrong_generation.provision_generation = Some(generation + 1);
    for wrong in [wrong_boot, wrong_image, wrong_generation] {
        assert!(value
            .publish_same_image_revival(&admitted, wrong, LATER.into())
            .is_err());
        assert_eq!(value, before);
    }

    value
        .publish_same_image_revival(&admitted, successor.clone(), LATER.into())
        .unwrap();
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(value.runtime.as_ref(), Some(&successor));
    assert_eq!(value.lifecycle.home, before.lifecycle.home);
    assert_eq!(value.lifecycle.checkpoints, before.lifecycle.checkpoints);
    assert!(value.lifecycle.suspended_runtime.is_none());
    assert!(value.lifecycle.runtime_provision.is_none());
    assert!(value.lifecycle.paused_notice.is_none());
    assert_published(&value, before.revision, &admitted);

    let settled = value.clone();
    assert!(value
        .publish_same_image_revival(&admitted, successor, LATER.into())
        .is_err());
    assert_eq!(value, settled);
}

#[test]
fn manual_image_update_credits_only_the_explicit_target_once() {
    let mut value = native();
    let original = value.runtime.clone().unwrap();
    let history = value.lifecycle.rotation.clone();
    let target = "image-v2";
    assert!(value
        .request_runtime_update(target.into(), false, NOW.into())
        .unwrap());
    let admitted = lease(
        value.operation_lease(),
        "manual-update",
        MajorOpKind::UpdateSandboxImage,
        NOW,
    );
    value
        .begin_image_rotation(target.into(), NOW.into(), admitted.clone())
        .unwrap();
    assert_eq!(
        active_lease(&value, MajorOpKind::UpdateSandboxImage),
        admitted
    );
    assert_eq!(value.admitted_runtime_update_target(), Some(target));
    assert_eq!(
        value.lifecycle.rollback_image.as_deref(),
        Some(original.runtime_version.as_str())
    );
    assert!(!value.runtime_update_request().unwrap().automatic);

    let before = value.clone();
    assert!(value.complete_runtime_update_publication(LATER).is_err());
    assert_eq!(value, before);

    let successor = successor_runtime(&original, target);
    value.lifecycle.runtime_generation_high_water = successor.provision_generation.unwrap();
    value.runtime = Some(successor.clone());
    value.complete_runtime_update_publication(LATER).unwrap();
    let request = value.runtime_update_request().unwrap();
    assert_eq!(request.target_version, target);
    assert_eq!(request.completed_at.as_deref(), Some(LATER));
    assert_eq!(value.runtime, Some(successor));
    assert_eq!(value.lifecycle.home, before.lifecycle.home);
    assert_eq!(value.lifecycle.rotation, history);
    let published = value.clone();
    value.complete_runtime_update_publication(RETRY_AT).unwrap();
    assert_eq!(value, published);
}

#[test]
fn wrong_operation_stale_fence_and_revision_overflow_are_atomic() {
    let mut wrong_kind = paused();
    seed_revive(&mut wrong_kind);
    let revive = active_lease(&wrong_kind, MajorOpKind::ReviveSandbox);
    let original = wrong_kind.clone();
    assert!(wrong_kind
        .complete_lifecycle_runtime_suspension(&revive.owner_member, revive.op_fence, LATER.into())
        .is_err());
    assert_eq!(wrong_kind, original);

    let mut value = native();
    seed_pause(&mut value, None);
    let admitted = active_lease(&value, MajorOpKind::PauseSandbox);
    let original = value.clone();
    assert!(value
        .complete_lifecycle_runtime_suspension(
            &admitted.owner_member,
            admitted.op_fence + 1,
            LATER.into()
        )
        .is_err());
    assert_eq!(value, original);

    value.revision = u64::MAX;
    let exhausted = value.clone();
    assert!(value
        .complete_lifecycle_runtime_suspension(
            &admitted.owner_member,
            admitted.op_fence,
            LATER.into()
        )
        .is_err());
    assert_eq!(value, exhausted);
}

#[test]
fn lifecycle_retry_keeps_exact_numbered_custody_and_increments_attempts() {
    let mut value = native();
    seed_pause(&mut value, None);
    let admitted = active_lease(&value, MajorOpKind::PauseSandbox);
    let before = value.clone();

    value
        .retry_lifecycle(
            RETRY_AT.into(),
            &admitted.owner_member,
            admitted.op_fence,
            LATER.into(),
        )
        .unwrap();

    assert_eq!(value.in_flight_operation(), Some(&admitted));
    assert_eq!(value.status, SandboxStatus::Pausing);
    assert_eq!(value.work.attempts, 1);
    assert_eq!(value.work.ready_at, RETRY_AT);
    assert_eq!(value.revision, before.revision + 1);
    assert_eq!(value.updated_at, LATER);
    assert!(value.work.lease.is_none());
    value.validate().unwrap();

    let mut mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&before),
        sandbox: value,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: LATER.into(),
        events: Vec::new(),
    };
    validate_lifecycle_mutation(&before, &[], &mutation).unwrap();
    mutation.events = vec![SandboxEventKind::Failed {
        failure: TypedFailure {
            class: "retryable_transient".into(),
            detail: "temporary failure".into(),
        },
    }];
    assert!(validate_lifecycle_mutation(&before, &[], &mutation).is_err());
}

#[test]
fn failed_revive_fences_publication_and_retains_both_checkpoints() {
    let mut value = paused();
    value.lifecycle.checkpoints.latest = Some(checkpoint(7, NOW));
    value.lifecycle.checkpoints.previous = Some(checkpoint(6, "2026-09-05T00:20:00Z"));
    seed_revive(&mut value);
    let admitted = active_lease(&value, MajorOpKind::ReviveSandbox);
    value
        .reserve_lifecycle_runtime_generation(
            2,
            &admitted.owner_member,
            admitted.op_fence,
            LATER.into(),
        )
        .unwrap();
    let source = value.lifecycle.suspended_runtime.clone().unwrap();
    let successor = successor_runtime(&source, &source.runtime_version);
    let mut rollback = admitted
        .take_over("rollback-member".into(), admitted.lease_until_ms)
        .unwrap();
    rollback.phase = OpExecPhase::FencingRollback;
    value.hydrate_operation_lease(Some(rollback.clone()));
    let before = value.clone();

    for unauthorized in [&admitted, &rollback] {
        assert!(value
            .publish_same_image_revival(unauthorized, successor.clone(), LATER.into())
            .is_err());
        assert_eq!(value, before);
    }
    assert_eq!(value.status, SandboxStatus::Reviving);
    assert!(value.failure.is_none());
    assert!(value.runtime.is_none());
    assert_eq!(value.lifecycle.suspended_runtime, Some(source));
    assert_eq!(value.lifecycle.checkpoints, before.lifecycle.checkpoints);
    assert_eq!(value.in_flight_operation(), Some(&rollback));
    assert_eq!(
        rollback.effect_keys(value.id.as_str()),
        admitted.effect_keys(value.id.as_str())
    );
    value.validate().unwrap();
}

#[test]
fn opportunistic_checkpoint_preserves_active_work_and_rejects_epoch_gaps() {
    let mut value = sandbox();
    value.work = SandboxWorkState::settled(RETRY_AT.into());
    let original = value.clone();

    assert!(value
        .publish_opportunistic_checkpoint(checkpoint(2, NOW), LATER.into())
        .is_err());
    assert_eq!(value, original);
    value
        .publish_opportunistic_checkpoint(checkpoint(1, NOW), LATER.into())
        .unwrap();
    assert_eq!(value.lifecycle.checkpoints.latest.unwrap().epoch, 1);
    assert_eq!(value.work, original.work);
    assert_eq!(value.revision, original.revision + 1);
}

pub(super) fn seed_pause(value: &mut Sandbox, notice: Option<String>) {
    if value.lifecycle.home.is_none() {
        value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
    }
    let runtime = value.runtime.as_mut().unwrap();
    let generation = *runtime.provision_generation.get_or_insert(1);
    value.lifecycle.runtime_generation_high_water = value
        .lifecycle
        .runtime_generation_high_water
        .max(generation);
    let admitted = lease(
        value.operation_lease(),
        "pause-sandbox",
        MajorOpKind::PauseSandbox,
        NOW,
    );
    value.begin_pause(NOW.into(), notice, admitted).unwrap();
}

pub(super) fn seed_revive(value: &mut Sandbox) {
    if value.lifecycle.home.is_none() {
        value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
    }
    if value.lifecycle.suspended_runtime.is_none() {
        let mut source = value
            .runtime
            .take()
            .unwrap_or_else(|| sandbox().runtime.unwrap());
        let generation = *source.provision_generation.get_or_insert(1);
        value.lifecycle.runtime_generation_high_water = value
            .lifecycle
            .runtime_generation_high_water
            .max(generation);
        value.lifecycle.suspended_runtime = Some(Box::new(source));
        value.status = SandboxStatus::Paused;
        value.lifecycle.home_recovery = value.lifecycle.select_home_recovery().unwrap();
    }
    let admitted = lease(
        value.operation_lease(),
        "revive-sandbox",
        MajorOpKind::ReviveSandbox,
        NOW,
    );
    value.begin_revive(NOW.into(), admitted).unwrap();
}

fn paused() -> Sandbox {
    let mut value = native();
    value.status = SandboxStatus::Paused;
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value.lifecycle.home_recovery = value.lifecycle.select_home_recovery().unwrap();
    value
}

fn successor_runtime(original: &RuntimeBinding, version: &str) -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some("c".repeat(32)),
        runtime_id: original.runtime_id.clone(),
        runtime_version: version.into(),
        provision_generation: Some(original.provision_generation.unwrap() + 1),
        bound_at: LATER.into(),
    }
}

fn active_lease(value: &Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    let lease = value.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, kind);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    lease.clone()
}

fn assert_published(value: &Sandbox, previous_revision: u64, settled_lease: &ActiveOpLease) {
    assert_eq!(value.revision, previous_revision + 1);
    assert_eq!(value.updated_at, LATER);
    assert!(value.work.lease.is_none());
    assert!(value.in_flight_operation().is_none());
    assert_eq!(value.operation_lease(), Some(settled_lease));
    value.validate().unwrap();
}
