use cma_sandbox_domain::agent_operation_error::AgentRuntimeError;
use cma_conversation_service::live_recovery_selection::{AttachmentIdentity, StagingOwner};
use cma_conversation_service::live_registry_rules::{
    registry_owner_ready, registry_published_current, registry_resolve_identity,
    registry_target_available, registry_prune_locks, registry_keep_lock, RegistryLookup,
    registry_fence_generation, registry_rollback_staged, registry_runtime_fence,
    registry_settings_read, registry_settings_wait, RegistrySettingsRead, RegistryStageOwner,
    registry_stage_owner, registry_related_owner, registry_next_nonce, registry_open_writer,
};

#[test]
fn checks_the_exact_owner_without_reading_a_wrong_generation() {
    let expected = ("agent-a", "member-a", 29, 1);
    let changed_protocol = ("agent-a", "member-a", 29, 2);
    assert!(!registry_owner_ready(8, 7, Some(expected), Some(expected), || panic!("stale generation")));
    assert!(!registry_owner_ready(8, 8, Some(expected), Some(changed_protocol), || panic!("wrong owner")));
    assert!(registry_owner_ready(8, 8, None, None, || panic!("unscoped lookup")));
    assert!(registry_owner_ready(8, 8, Some(expected), Some(expected), || false));
    assert!(!registry_owner_ready(8, 8, Some(expected), Some(expected), || true));
}

#[test]
fn checks_publication_then_writer_then_owner() {
    assert!(!registry_published_current(false, || panic!("unpublished"), || panic!("unpublished")));
    assert!(!registry_published_current(true, || false, || panic!("writer closed")));
    assert!(!registry_published_current(true, || true, || false));
    assert!(registry_published_current(true, || true, || true));
}

#[test]
fn checks_identity_before_manager_currency() {
    let missing = RegistryLookup::MissingConnection;
    assert_eq!(registry_resolve_identity("c-a", "c-b", true, || panic!("different conversation")), missing);
    assert_eq!(registry_resolve_identity("c-a", "c-a", false, || panic!("unpublished")), missing);
    assert_eq!(registry_resolve_identity("c-a", "c-a", true, || false), RegistryLookup::StaleManager);
    assert_eq!(registry_resolve_identity("c-a", "c-a", true, || true), RegistryLookup::Ready);
}

#[test]
fn checks_writer_before_exact_target_and_owner() {
    let target = ("conv-a", 4);
    let mut wrote = false;
    let selected = registry_target_available(
        target, ("conv-b", 4), true, || { wrote = true; true }, || panic!("wrong target"),
    );
    assert!(!selected && wrote);
    assert!(!registry_target_available(target, target, true, || false, || panic!("closed writer")));
    assert!(!registry_target_available(target, target, false, || panic!("unpublished"), || panic!("unpublished")));
    assert!(registry_target_available(target, target, true, || true, || true));
}

#[test]
fn starts_lock_pruning_at_sixty_four() {
    assert!(!registry_prune_locks(63));
    assert!(registry_prune_locks(64));
    assert!(registry_prune_locks(65));
}

#[test]
fn keeps_only_locks_with_strong_references() {
    assert!(!registry_keep_lock(0));
    assert!(registry_keep_lock(1));
    assert!(registry_keep_lock(2));
}

#[test]
fn only_removes_the_original_inserted_staged_attachment() {
    let attachment = AttachmentIdentity {
        conversation: "conv-a",
        generation: 6,
        fence: 13,
        nonce: 3,
    };
    let successor = AttachmentIdentity { nonce: 4, ..attachment };
    assert!(registry_rollback_staged(true, attachment, Some(attachment)));
    assert!(!registry_rollback_staged(true, attachment, Some(successor)));
    assert!(!registry_rollback_staged(false, attachment, Some(attachment)));
    assert!(!registry_rollback_staged(true, attachment, None));
}

#[test]
fn preserves_explicit_fence_generation_and_watermark_fallback() {
    assert_eq!(registry_fence_generation(Some(9), || panic!("explicit generation")), 9);
    assert_eq!(registry_fence_generation(None, || Some(13)), 13);
    assert_eq!(registry_fence_generation(None, || None), 0);
}

#[test]
fn settings_retries_only_missing_connection() {
    assert_eq!(registry_settings_read(Ok(71)), RegistrySettingsRead::Return(Ok(71)));
    assert_eq!(registry_settings_read::<i32>(Err(AgentRuntimeError::NotFound)), RegistrySettingsRead::Recover);
    let stale = AgentRuntimeError::StaleGeneration;
    assert_eq!(registry_settings_read::<i32>(Err(stale.clone())), RegistrySettingsRead::Return(Err(stale)));
    let unavailable = AgentRuntimeError::Unavailable("runtime not ready".into());
    assert_eq!(
        registry_settings_read::<i32>(Err(unavailable.clone())),
        RegistrySettingsRead::Return(Err(unavailable)),
    );
}

#[test]
fn settings_timeout_keeps_missing_connection() {
    assert_eq!(registry_settings_wait::<()>(Ok(())), Ok(()));
    assert_eq!(registry_settings_wait(Err(13)), Err(AgentRuntimeError::NotFound));
}

#[test]
fn rejects_the_zero_fence_only() {
    assert!(!registry_runtime_fence(0));
    assert!(registry_runtime_fence(1));
    assert!(registry_runtime_fence(u64::MAX));
}

#[test]
fn staging_compares_only_with_the_current_owner() {
    assert_eq!(registry_stage_owner::<u64>(None, None), RegistryStageOwner::Local);
    assert_eq!(registry_stage_owner(None, Some((4, true))), RegistryStageOwner::Adopting);
    assert_eq!(registry_stage_owner(None, Some((4, false))), RegistryStageOwner::Unavailable);
    assert_eq!(registry_stage_owner(Some(3), None), RegistryStageOwner::Unavailable);
    assert_eq!(registry_stage_owner(Some(3), Some((4, true))), RegistryStageOwner::Compare { retained: 3, requested: 4 });
}

#[test]
fn staging_consults_only_the_reached_task_or_former_owner() {
    let owner = ("agent-a", "member-a", 17, 1);
    let other = ("agent-a", "member-a", 17, 2);
    assert_eq!(
        registry_related_owner(true, true, owner, owner, || false, || panic!("same handle")),
        StagingOwner::Same { task_finished: Some(false) },
    );
    assert_eq!(
        registry_related_owner(true, false, owner, owner, || panic!("replacement"), || panic!("same handle")),
        StagingOwner::Same { task_finished: None },
    );
    assert_eq!(
        registry_related_owner(false, true, owner, owner, || panic!("different handle"), || true),
        StagingOwner::Different { former_current: true, same_token: false },
    );
    assert_eq!(
        registry_related_owner(false, true, owner, other, || panic!("different handle"), || false),
        StagingOwner::Different { former_current: false, same_token: false },
    );
}

#[test]
fn registry_nonce_keeps_the_exact_successor_or_overflow() {
    assert_eq!(registry_next_nonce(0), Some(1));
    assert_eq!(registry_next_nonce(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(registry_next_nonce(u64::MAX), None);
}

#[test]
fn gives_only_the_original_open_writer() {
    let writer = 71u64;
    assert!(std::ptr::eq(registry_open_writer(false, &writer).unwrap(), &writer));
    assert_eq!(registry_open_writer(true, &writer), None);
}
