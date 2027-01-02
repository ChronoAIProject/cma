#[path = "boundary/observation_command_rules.rs"]
mod observation_command_rules;
#[path = "boundary/observation_batch_rules.rs"]
mod observation_batch_rules;
#[path = "boundary/observation_cache_admission_rules.rs"]
mod observation_cache_admission_rules;
#[path = "boundary/observation_generation_rules.rs"]
mod observation_generation_rules;
#[path = "boundary/observation_refresh_rules.rs"]
mod observation_refresh_rules;
#[path = "boundary/observation_release_rules.rs"]
mod observation_release_rules;
#[path = "boundary/observation_renewal_rules.rs"]
mod observation_renewal_rules;
#[path = "boundary/observation_subscription_rules.rs"]
mod observation_subscription_rules;
#[path = "boundary/first_message.rs"]
mod first_message;
#[path = "boundary/live_recovery_selection.rs"]
mod live_recovery_selection;
#[path = "boundary/scheduler_pickup.rs"]
mod scheduler_pickup;
#[path = "boundary/missing_recovery.rs"]
mod missing_recovery;
#[path = "boundary/operation_parent.rs"]
mod operation_parent;
#[path = "boundary/linear_input.rs"]
mod linear_input;
#[path = "boundary/claimed_service_rules.rs"]
mod claimed_service_rules;
#[path = "boundary/managed_refresh.rs"]
mod managed_refresh;
#[path = "boundary/operation_commit.rs"]
mod operation_commit;
#[path = "boundary/operation_outcome.rs"]
mod operation_outcome;
#[path = "boundary/operation_funding.rs"]
mod operation_funding;
#[path = "boundary/operation_authority.rs"]
mod operation_authority;
#[path = "boundary/operation_admission.rs"]
mod operation_admission;
#[path = "boundary/operation_prewrite.rs"]
mod operation_prewrite;
#[path = "boundary/operation_queue.rs"]
mod operation_queue;
#[path = "boundary/settings_replay.rs"]
mod settings_replay;
#[path = "boundary/call_failure.rs"]
mod call_failure;

#[tokio::test(start_paused = true)]
async fn reconciliation_uses_confirmed_fold_age_and_bounded_failure_backoff() {
    use cma_conversation_service::ReconcileSchedule;
    use layer2_core::ids::AgentCommandId;
    use std::time::Duration;
    use tokio::time::Instant;

    let key = AgentCommandId("cmd_contract".into());
    let now = Instant::now();
    let mut schedule = ReconcileSchedule::new(true);
    assert!(!schedule.current(&key, now, false));
    schedule.succeeded(&key, now);
    assert!(schedule.current(&key, now + Duration::from_secs(4), true));
    assert!(!schedule.current(&key, now + Duration::from_secs(5), true));
    assert!(schedule.current(&key, now + Duration::from_secs(299), false));
    assert!(!schedule.current(&key, now + Duration::from_secs(300), false));

    for expected in [250, 500, 1000, 2000, 4000, 5000, 5000] {
        assert_eq!(schedule.failed(&key, now), Duration::from_millis(expected));
        assert!(!schedule.current(&key, now, false));
    }
    schedule.succeeded(&key, now);
    assert_eq!(schedule.failed(&key, now), Duration::from_millis(250));
    let mut disabled = ReconcileSchedule::new(false);
    disabled.succeeded(&key, now);
    assert!(!disabled.current(&key, now, false));
    assert_eq!(disabled.failed(&key, now), Duration::ZERO);
}

#[test]
fn retry_plan_keeps_existing_entries_at_capacity() {
    use cma_conversation_service::retry_after_invalidation;

    let new = retry_after_invalidation(true, None, 4095);
    assert_eq!((new.remember, new.delay_ms), (Some(1), 250));
    let full = retry_after_invalidation(true, None, 4096);
    assert_eq!((full.remember, full.delay_ms), (None, 250));
    let retained = retry_after_invalidation(true, Some(5), 4096);
    assert_eq!((retained.remember, retained.delay_ms), (Some(6), 5000));
    let capped = retry_after_invalidation(true, Some(u32::MAX), 4096);
    assert_eq!((capped.remember, capped.delay_ms), (Some(6), 5000));
    let disabled = retry_after_invalidation(false, Some(4), 4095);
    assert_eq!((disabled.remember, disabled.delay_ms), (None, 0));
}

#[test]
fn media_claim_keeps_original_attachment_identity() {
    use cma_conversation_service::media_continuations::{
        protocol::{MediaArtifactClaim, MediaContinuationKind},
        MediaError,
    };
    use serde_json::json;

    let payload = json!({
        "attachment_index": 31,
        "kind": "transcript",
        "name": "clip.wav",
        "media_type": "audio/wav",
        "size_bytes": 20971520,
        "content_sha256": "a".repeat(64),
        "source_sha256": "b".repeat(64),
        "text_sha256": "c".repeat(64)
    });
    let claim: MediaArtifactClaim = serde_json::from_value(payload.clone()).unwrap();
    assert!(matches!(claim.validate(), Ok(())));
    assert_eq!(serde_json::to_value(&claim).unwrap(), payload);
    let mut expected = payload;
    expected["kind"] = json!("original");
    expected["content_sha256"] = json!("b".repeat(64));
    expected["text_sha256"] = serde_json::Value::Null;
    assert_eq!(serde_json::to_value(claim.original()).unwrap(), expected);
    let original: MediaArtifactClaim = serde_json::from_value(expected).unwrap();
    assert!(original.is_original_of(&claim));
    assert!(!claim.is_original_of(&claim));
    assert!(!MediaArtifactClaim {
        content_sha256: claim.content_sha256.clone(),
        ..original
    }
    .is_original_of(&claim));
    assert!(matches!(
        MediaArtifactClaim {
            attachment_index: 32,
            ..claim.clone()
        }
        .validate(),
        Err(MediaError::Invalid)
    ));
    assert!(matches!(
        MediaArtifactClaim {
            size_bytes: 20971521,
            ..claim.clone()
        }
        .validate(),
        Err(MediaError::Invalid)
    ));
    assert!(matches!(
        MediaArtifactClaim {
            kind: MediaContinuationKind::Original,
            ..claim
        }
        .validate(),
        Err(MediaError::Invalid)
    ));
}

#[test]
fn media_upload_replay_requires_every_intent_field() {
    use cma_conversation_service::media_continuations::{
        protocol::{MediaArtifactClaim, MediaContinuationKind},
        MediaUploadRecord,
    };
    use layer2_core::{ids::AgentCommandId, AgentId};

    let artifact = MediaArtifactClaim {
        attachment_index: 2,
        kind: MediaContinuationKind::Transcript,
        content_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        name: "clip.wav".into(),
        media_type: "audio/wav".into(),
        size_bytes: 4096,
        text_sha256: Some("c".repeat(64)),
    };
    let record = MediaUploadRecord {
        id: "att_original".into(),
        parent_command_id: AgentCommandId("cmd_original".into()),
        parent_fingerprint: "d".repeat(64),
        agent_id: AgentId("agt_original".into()),
        binding_generation: 5,
        source_generation: Some(7),
        source_expires_at: 2_000_000_000,
        artifact: artifact.clone(),
        receipt: None,
    };
    let completed = MediaUploadRecord {
        receipt: Some(record.expected_receipt()),
        ..record.clone()
    };
    assert!(record.same_intent(&completed));
    assert!(completed.same_intent(&record));

    for changed in [
        MediaUploadRecord {
            id: "att_other".into(),
            ..record.clone()
        },
        MediaUploadRecord {
            parent_command_id: AgentCommandId("cmd_other".into()),
            ..record.clone()
        },
        MediaUploadRecord {
            parent_fingerprint: "e".repeat(64),
            ..record.clone()
        },
        MediaUploadRecord {
            agent_id: AgentId("agt_other".into()),
            ..record.clone()
        },
        MediaUploadRecord {
            binding_generation: 6,
            ..record.clone()
        },
        MediaUploadRecord {
            source_generation: Some(8),
            ..record.clone()
        },
        MediaUploadRecord {
            source_generation: None,
            ..record.clone()
        },
        MediaUploadRecord {
            source_expires_at: 2_000_000_001,
            ..record.clone()
        },
    ] {
        assert!(!record.same_intent(&changed), "accepted {changed:?}");
    }

    for changed in [
        MediaArtifactClaim {
            attachment_index: 3,
            ..artifact.clone()
        },
        MediaArtifactClaim {
            kind: MediaContinuationKind::TextExcerpt,
            ..artifact.clone()
        },
        MediaArtifactClaim {
            content_sha256: "b".repeat(64),
            ..artifact.clone()
        },
        MediaArtifactClaim {
            source_sha256: "a".repeat(64),
            ..artifact.clone()
        },
        MediaArtifactClaim {
            name: "other.wav".into(),
            ..artifact.clone()
        },
        MediaArtifactClaim {
            media_type: "audio/ogg".into(),
            ..artifact.clone()
        },
        MediaArtifactClaim {
            size_bytes: 4097,
            ..artifact.clone()
        },
        MediaArtifactClaim {
            text_sha256: Some("d".repeat(64)),
            ..artifact.clone()
        },
        MediaArtifactClaim {
            text_sha256: None,
            ..artifact
        },
    ] {
        assert!(
            !record.same_intent(&MediaUploadRecord {
                artifact: changed.clone(),
                ..record.clone()
            }),
            "accepted {changed:?}"
        );
    }
}

#[test]
fn media_source_requires_a_live_window_and_revisioned_binding_parent() {
    use cma_conversation_service::media_continuations::{
        parent_source_is_valid, source_window_is_current,
    };

    assert!(source_window_is_current(64, 63, None));
    assert!(source_window_is_current(64, 63, Some(1)));
    assert!(!source_window_is_current(63, 63, Some(1)));
    assert!(!source_window_is_current(64, 63, Some(0)));
    assert!(!source_window_is_current(-1, 0, None));
    assert!(!source_window_is_current(i64::MAX, u64::MAX, Some(1)));
    assert!(parent_source_is_valid(
        false,
        true,
        Some(1),
        b"binding:channel"
    ));
    assert!(parent_source_is_valid(false, true, Some(1), b"binding:"));
    assert!(!parent_source_is_valid(
        true,
        true,
        Some(1),
        b"binding:channel"
    ));
    assert!(!parent_source_is_valid(
        false,
        false,
        Some(1),
        b"binding:channel"
    ));
    assert!(!parent_source_is_valid(
        false,
        true,
        None,
        b"binding:channel"
    ));
    assert!(!parent_source_is_valid(
        false,
        true,
        Some(0),
        b"binding:channel"
    ));
    assert!(!parent_source_is_valid(
        false,
        true,
        Some(1),
        b"bindingchannel"
    ));
}

#[test]
fn command_entry_refuses_channel_before_first_message() {
    use cma_conversation_service::{command_entry, CommandEntry};

    assert_eq!(command_entry(true, true), CommandEntry::RefuseChannel);
    assert_eq!(command_entry(true, false), CommandEntry::RefuseChannel);
    assert_eq!(command_entry(false, true), CommandEntry::FirstMessage);
    assert_eq!(command_entry(false, false), CommandEntry::ResourceAuthority);
}

#[test]
fn fold_plans_preserve_exact_age_and_capacity() {
    use cma_conversation_service::{
        confirmed_fold_is_fresh, successful_fold_plan, SuccessfulFoldPlan,
    };

    assert!(!confirmed_fold_is_fresh(true, None, false));
    assert!(!confirmed_fold_is_fresh(false, Some(0), false));
    assert!(confirmed_fold_is_fresh(true, Some(4), true));
    assert!(!confirmed_fold_is_fresh(true, Some(5), true));
    assert!(confirmed_fold_is_fresh(true, Some(299), false));
    assert!(!confirmed_fold_is_fresh(true, Some(300), false));
    assert_eq!(
        successful_fold_plan(true, 4095),
        SuccessfulFoldPlan::ClearFailuresThenInsertFold
    );
    assert_eq!(
        successful_fold_plan(true, 4096),
        SuccessfulFoldPlan::ClearFailuresThenRefreshExistingFold
    );
    assert_eq!(
        successful_fold_plan(false, 0),
        SuccessfulFoldPlan::ClearFailures
    );
}

#[test]
fn media_upload_receipt_renders_the_exact_stored_path() {
    use cma_conversation_service::media_continuations::{
        protocol::{MediaArtifactClaim, MediaContinuationKind},
        MediaUploadRecord,
    };
    use layer2_core::{ids::AgentCommandId, AgentId};

    let digest = "a".repeat(64);
    let record = MediaUploadRecord {
        id: "att_upload".into(),
        parent_command_id: AgentCommandId("cmd_original".into()),
        parent_fingerprint: "b".repeat(64),
        agent_id: AgentId("agt_a".into()),
        binding_generation: 2,
        source_generation: Some(4),
        source_expires_at: 2_000_000_000,
        artifact: MediaArtifactClaim {
            attachment_index: 0,
            kind: MediaContinuationKind::Original,
            content_sha256: digest.clone(),
            source_sha256: digest.clone(),
            name: "sample.wav".into(),
            media_type: "audio/wav".into(),
            size_bytes: 8192,
            text_sha256: None,
        },
        receipt: None,
    };
    let receipt = record.expected_receipt();
    assert_eq!(
        receipt.path,
        "/home/attachments/agt_a/att_upload/sample.wav"
    );
    assert_eq!(receipt.id, "att_upload");
    assert_eq!(receipt.agent_id, AgentId("agt_a".into()));
    assert_eq!(receipt.name, "sample.wav");
    assert_eq!(receipt.media_type, "audio/wav");
    assert_eq!(receipt.size_bytes, 8192);
    assert_eq!(receipt.sha256, digest);
}

#[test]
fn readback_projection_keeps_all_original_fields() {
    let agent = "agt A".to_owned();
    let command = "cmd B".to_owned();
    let holder = "worker C".to_owned();
    let claim = cma_conversation_service::execution_policy::borrow_readback_claim(
        &agent, &command, &holder, 17,
    );
    assert_eq!((claim.agent, claim.command, claim.holder, claim.fence), ("agt A", "cmd B", "worker C", 17));
}

#[test]
fn command_fast_paths_keep_exact_authority_and_queue_window() {
    use cma_conversation_service::execution_policy::*;

    let claim = ReadbackClaim { agent: "agt_a", command: "cmd_a", holder: "worker-a", fence: 7 };
    assert!(same_readback_claim(Some(claim), Some(claim)));
    assert!(same_readback_claim(None, None));
    assert!(!same_readback_claim(Some(claim), None));
    assert!(!same_readback_claim(None, Some(claim)));
    for changed in [
        ReadbackClaim { agent: "agt_b", ..claim },
        ReadbackClaim { command: "cmd_b", ..claim },
        ReadbackClaim { holder: "worker-b", ..claim },
        ReadbackClaim { fence: 8, ..claim },
    ] {
        assert!(!same_readback_claim(Some(claim), Some(changed)));
    }

    let equal = QueueLeaseWindow {
        expiry: "2030-01-01T00:00:01Z",
        deadline: "2030-01-01T00:00:01Z",
        expiry_second: None,
        deadline_second: None,
    };
    let short = QueueLeaseWindow {
        expiry: "2030-01-01T00:00:00Z",
        deadline: equal.deadline,
        expiry_second: Some(1_893_456_000),
        deadline_second: Some(1_893_456_001),
    };
    let longer = QueueLeaseWindow {
        expiry: "2030-01-01T00:00:02Z",
        expiry_second: Some(1_893_456_002),
        ..short
    };
    assert_eq!(
        command_readback_route(true, true, Some(equal)),
        CommandReadbackRoute::ReuseInterruptClaim
    );
    assert_eq!(
        command_readback_route(true, true, Some(longer)),
        CommandReadbackRoute::ReuseInterruptClaim
    );
    assert_eq!(
        command_readback_route(true, true, Some(short)),
        CommandReadbackRoute::ReadDurableClaim
    );
    assert_eq!(
        command_readback_route(true, true, None),
        CommandReadbackRoute::ReadDurableClaim
    );
    assert_eq!(
        command_readback_route(true, false, Some(equal)),
        CommandReadbackRoute::ReadDurableClaim
    );
    assert_eq!(
        command_readback_route(false, true, Some(equal)),
        CommandReadbackRoute::Reauthorize
    );

    assert_eq!(
        command_claim_route(Some(19u64), true, Some(equal)),
        CommandClaimRoute::ReuseInterruptClaim(19),
    );
    assert_eq!(
        command_claim_route(Some(71u64), true, Some(short)),
        CommandClaimRoute::ReadDurableClaim(71),
    );
    assert_eq!(
        command_claim_route(Some(81u64), false, Some(longer)),
        CommandClaimRoute::ReadDurableClaim(81),
    );
    assert_eq!(
        command_claim_route::<u64>(None, true, Some(equal)),
        CommandClaimRoute::Reauthorize,
    );

    assert_eq!(
        cached_lineage_route(CachedLineage::Eligible, true, false, true, false, false),
        CachedLineageRoute::UseCachedLineage
    );
    assert_eq!(
        cached_lineage_route(CachedLineage::Eligible, false, true, true, true, true),
        CachedLineageRoute::InspectCurrentLineage
    );
    assert_eq!(
        cached_lineage_route(CachedLineage::WaitingForTurn, true, true, false, true, true),
        CachedLineageRoute::WaitForTurn
    );
    assert!(!interrupt_queue_expired(false, Some(10), Some(11)));
    assert!(!interrupt_queue_expired(true, Some(10), Some(9)));
    assert!(interrupt_queue_expired(true, Some(10), Some(10)));
    assert!(!interrupt_queue_expired(true, None, Some(10)));
    assert_eq!(
        authorized_command_route(AuthorizedCommand::<u64, u64>::Revive(31), true, None::<u32>),
        AuthorizedCommandRoute::ReturnRevival(31)
    );
    assert_eq!(
        authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), true, None::<u32>),
        AuthorizedCommandRoute::RefuseMissingGuard
    );
    assert_eq!(
        authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), true, Some(19u32)),
        AuthorizedCommandRoute::AttachSourceGuard(13, 19)
    );
    assert_eq!(
        authorized_command_route(AuthorizedCommand::<u64, u64>::Execute(13), false, None::<u32>),
        AuthorizedCommandRoute::Execute(13)
    );
}

#[test]
fn queued_authority_keeps_readiness_evidence() {
    use cma_conversation_service::execution_policy::{
        queued_authority_readiness, AuthorizedCommand, QueuedAuthorityReadiness,
    };

    assert_eq!(
        queued_authority_readiness::<u64, u64, u32>(Ok(AuthorizedCommand::Revive(31))),
        Ok((QueuedAuthorityReadiness::NeedsPreparation, AuthorizedCommand::Revive(31)))
    );
    assert_eq!(
        queued_authority_readiness::<u64, u64, u32>(Ok(AuthorizedCommand::Execute(13))),
        Ok((QueuedAuthorityReadiness::Ready, AuthorizedCommand::Execute(13)))
    );
    assert_eq!(
        queued_authority_readiness::<u64, u64, u32>(Err(19)),
        Err(19)
    );
}

#[test]
fn reauthorization_keeps_execution_and_exact_refusal() {
    use cma_conversation_service::execution_policy::{requested_execution_authority, AuthorizedCommand};

    assert_eq!(
        requested_execution_authority::<u64, u64, u32>(Ok(AuthorizedCommand::Execute(13))),
        Ok(13)
    );
    assert_eq!(
        requested_execution_authority::<u64, u64, u32>(Ok(AuthorizedCommand::Revive(31))),
        Err(None)
    );
    assert_eq!(
        requested_execution_authority::<u64, u64, u32>(Err(Some(19))),
        Err(Some(19))
    );
    assert_eq!(
        requested_execution_authority::<u64, u64, u32>(Err(None)),
        Err(None)
    );
}

#[test]
fn command_dispatch_rechecks_only_an_in_window_conflict() {
    use cma_conversation_service::execution_policy::{
        command_dispatch_result, conflict_target_outcome, CommandDispatchAction,
        CommandDispatchObservation, ConflictTargetOutcome,
    };

    assert_eq!(
        command_dispatch_result::<u32>(CommandDispatchObservation::Conflict { expired: true }),
        CommandDispatchAction::QueueTimeout
    );
    assert_eq!(
        command_dispatch_result::<u32>(CommandDispatchObservation::Conflict { expired: false }),
        CommandDispatchAction::InspectCurrentTarget
    );
    assert_eq!(
        command_dispatch_result::<u32>(CommandDispatchObservation::Completed),
        CommandDispatchAction::Finished
    );
    assert_eq!(
        command_dispatch_result(CommandDispatchObservation::OtherFailure(23u32)),
        CommandDispatchAction::Classify(23)
    );
    assert_eq!(
        conflict_target_outcome(Err(Some(17u32))),
        ConflictTargetOutcome::Reject(17)
    );
    assert_eq!(conflict_target_outcome::<u32>(Ok(())), ConflictTargetOutcome::Retry);
    assert_eq!(conflict_target_outcome::<u32>(Err(None)), ConflictTargetOutcome::Retry);
}

#[test]
fn command_target_requires_an_agent_in_the_current_snapshot() {
    use cma_conversation_service::execution_policy::current_command_target;

    let agent = 17u64;
    let sandbox = 23u64;
    let (target, parent) = current_command_target(Some(&agent), &sandbox).expect("current target");
    assert!(std::ptr::eq(target, &agent));
    assert!(std::ptr::eq(parent, &sandbox));
    assert_eq!(current_command_target::<u64, u64>(None, &sandbox), None);
}

#[test]
fn trigger_claim_readiness_keeps_the_original_refusal() {
    use cma_conversation_service::execution_policy::{trigger_claim_readiness, TriggerClaimReadiness};

    assert_eq!(trigger_claim_readiness::<u32>(Ok(())), TriggerClaimReadiness::Ready);
    assert_eq!(
        trigger_claim_readiness(Err(Some(43u32))),
        TriggerClaimReadiness::Reject(43)
    );
    assert_eq!(trigger_claim_readiness::<u32>(Err(None)), TriggerClaimReadiness::Retry);
}

#[test]
fn revival_source_uses_only_the_original_continuation_guard() {
    use cma_conversation_service::failure_policy::{revival_source_route, RevivalSourceRoute};

    assert_eq!(revival_source_route(false, Some(37u32)), RevivalSourceRoute::Ordinary);
    assert_eq!(revival_source_route::<u32>(false, None), RevivalSourceRoute::Ordinary);
    assert_eq!(revival_source_route(true, Some(41u32)), RevivalSourceRoute::Check(41));
    assert_eq!(revival_source_route::<u32>(true, None), RevivalSourceRoute::MissingGuard);
}

#[test]
fn participant_control_requires_the_original_member_kind() {
    use cma_conversation_service::resource_participant_route::{
        participant_control_route, ParticipantControl, ParticipantKind,
    };

    let execution = ParticipantControl::Execution(17u32);
    let release = ParticipantControl::Release(39u32);
    assert_eq!(
        participant_control_route::<u32, u32>(&execution, ParticipantKind::Release),
        None
    );
    assert_eq!(
        participant_control_route::<u32, u32>(&release, ParticipantKind::Execution),
        None
    );
    let checked_execution =
        participant_control_route::<u32, u32>(&execution, ParticipantKind::Execution).unwrap();
    let checked_release =
        participant_control_route::<u32, u32>(&release, ParticipantKind::Release).unwrap();
    assert!(std::ptr::eq(checked_execution, &execution));
    assert!(std::ptr::eq(checked_release, &release));
}

#[test]
fn failure_policies_preserve_refusals_and_retries() {
    use cma_conversation_service::failure_policy::*;

    assert_eq!(
        operation_failure(OperationFailure::Budget(73)),
        AttemptFailure::Reject(CommandRefusal::Budget(73))
    );
    assert_eq!(
        operation_failure::<u16>(OperationFailure::CapacityUnavailable),
        AttemptFailure::Reject(CommandRefusal::SessionCapacity)
    );
    assert_eq!(
        operation_failure::<u16>(OperationFailure::StatusConflict { live: true }),
        AttemptFailure::Retry
    );
    assert_eq!(
        operation_failure::<u16>(OperationFailure::StatusConflict { live: false }),
        AttemptFailure::Reject(CommandRefusal::AgentUnavailable)
    );
    assert_eq!(
        operation_failure::<u16>(OperationFailure::AttachmentUnavailable),
        AttemptFailure::RetryAttachment
    );
    assert_eq!(
        authority_failure(AuthorityFailure::AccessRevalidationRequired),
        AuthorityFailurePlan::Retry
    );
    assert_eq!(
        authority_failure(AuthorityFailure::Custody(CustodyFailure::Revoked)),
        AuthorityFailurePlan::AuthorityRevoked
    );
    assert_eq!(
        authority_failure(AuthorityFailure::StoreTargetMissing),
        AuthorityFailurePlan::AgentUnavailable
    );
    assert_eq!(
        custody_label(CustodyFailure::RenewalRequired),
        "custody_renewal_required"
    );
    assert_eq!(
        custody_label(CustodyFailure::Unavailable),
        "custody_unavailable"
    );
    assert_eq!(custody_label(CustodyFailure::Revoked), "custody_revoked");
    assert_eq!(
        revival_guard_plan(false, None),
        RevivalGuardPlan::AuthorityRevoked
    );
    assert_eq!(
        revival_guard_plan(true, Some(CustodyFailure::Revoked)),
        RevivalGuardPlan::AgentUnavailable
    );
    assert_eq!(
        revival_guard_plan(true, Some(CustodyFailure::Unavailable)),
        RevivalGuardPlan::AuthorityUnavailable
    );
    assert_eq!(revival_guard_plan(true, None), RevivalGuardPlan::Continue);
    assert_eq!(
        preparation_gate(false, false, true),
        PreparationGate::InvalidCommand
    );
    assert_eq!(
        preparation_gate(true, true, true),
        PreparationGate::ClaimChanged
    );
    assert_eq!(
        preparation_gate(true, true, false),
        PreparationGate::Authorize
    );
    assert_eq!(
        preparation_readiness_failure(PreparationReadiness::Refused(29)),
        PreparationFailure::Rejected(29)
    );
    assert_eq!(
        preparation_readiness_failure::<u16>(PreparationReadiness::Waiting),
        PreparationFailure::StateChanged
    );
    assert_eq!(
        preparation_readiness_failure::<u16>(PreparationReadiness::Retry),
        PreparationFailure::AuthorityUnavailable
    );
    assert_eq!(
        context_failure(ContextFailure::Budget(44)),
        PreparationFailure::Rejected(CommandRefusal::Budget(44))
    );
    assert_eq!(
        context_failure::<u16>(ContextFailure::ChangingLifecycle),
        PreparationFailure::StateChanged
    );
    assert_eq!(
        context_failure::<u16>(ContextFailure::DependencyUnavailable),
        PreparationFailure::DependencyUnavailable
    );
}

#[test]
fn attestation_requires_exact_source_and_bounded_messages() {
    use cma_conversation_service::media_continuations::attestation_policy::gateway_origin_is_allowed;
    assert!(gateway_origin_is_allowed("http", "", false, false, false));
    assert!(gateway_origin_is_allowed("https", "", false, false, false));
    assert!(!gateway_origin_is_allowed("ftp", "", false, false, false));
    assert!(!gateway_origin_is_allowed(
        "https", "user", false, false, false
    ));
    assert!(!gateway_origin_is_allowed("https", "", true, false, false));
    assert!(!gateway_origin_is_allowed("https", "", false, true, false));
    assert!(!gateway_origin_is_allowed("https", "", false, false, true));

    use cma_conversation_service::media_continuations::attestation_policy::*;
    use AttestationAction as Action;
    use AttestationObservation as Observation;

    assert!(parent_lookup_allowed(true, 31));
    assert!(!parent_lookup_allowed(true, 32));
    assert!(!parent_lookup_allowed(false, 0));
    assert!(parent_binding_matches("binding-a", "binding-a"));
    assert!(!parent_binding_matches("binding-a", "binding-b"));
    let expected = || ExpectedActivity {
        event_id: "evt_a",
        channel_id: "channel",
        conversation_id: "conversation",
        reference: "original",
    };
    let observed = || RetainedActivity {
        kind: Some("message"),
        has_attachment_source: true,
        event_id: Some("evt_a"),
        channel_id: Some("channel"),
        conversation_id: Some("conversation"),
        reference: Some("original"),
    };
    assert!(activity_attestation_matches(expected(), observed()));
    assert!(!activity_attestation_matches(
        expected(),
        RetainedActivity {
            reference: Some("different"),
            ..observed()
        }
    ));
    assert!(!activity_attestation_matches(
        expected(),
        RetainedActivity {
            has_attachment_source: false,
            ..observed()
        }
    ));
    assert!(!activity_attestation_matches(
        expected(),
        RetainedActivity {
            kind: None,
            ..observed()
        }
    ));
    assert_eq!(
        attestation_action(Observation::RequestLength(16_384)),
        Action::Continue
    );
    assert_eq!(
        attestation_action(Observation::RequestLength(16_385)),
        Action::Invalid
    );
    assert_eq!(
        attestation_action(Observation::Headers {
            status: 503,
            content_length: None
        }),
        Action::Unavailable
    );
    assert_eq!(
        attestation_action(Observation::Headers {
            status: 200,
            content_length: None
        }),
        Action::Continue
    );
    assert_eq!(
        attestation_action(Observation::Headers {
            status: 200,
            content_length: Some(16_385)
        }),
        Action::Unavailable
    );
    assert_eq!(
        attestation_action(Observation::Chunk {
            received: 16_383,
            added: 1
        }),
        Action::Continue
    );
    assert_eq!(
        attestation_action(Observation::Chunk {
            received: 16_384,
            added: 1
        }),
        Action::Unavailable
    );
    assert_eq!(
        attestation_action(Observation::Chunk {
            received: 1,
            added: usize::MAX
        }),
        Action::Unavailable
    );
    assert_eq!(
        attestation_action(Observation::CurrentFlag(false)),
        Action::Forbidden
    );
    assert_eq!(
        attestation_action(Observation::CurrentFlag(true)),
        Action::Continue
    );
}

#[test]
fn media_upload_policy_requires_exact_record_body_and_receipt() {
    use cma_conversation_service::media_continuations::upload_policy::*;

    let expected_id = "att_parent".to_string();
    let other_id = "att_other".to_string();
    let original = UploadRecordShape {
        id: &expected_id,
        derived_id: &expected_id,
        original: true,
        has_derived_digest: false,
        parent_fingerprint_bytes: 64,
        binding_generation: 2,
        source_generation: None,
        source_expiry: 100,
    };
    assert!(upload_record_shape_is_valid(original));
    assert!(!upload_record_shape_is_valid(UploadRecordShape {
        id: &other_id,
        ..original
    }));
    assert!(!upload_record_shape_is_valid(UploadRecordShape {
        source_expiry: 0,
        ..original
    }));
    assert!(!upload_record_shape_is_valid(UploadRecordShape {
        source_generation: Some(0),
        ..original
    }));
    assert!(!upload_record_shape_is_valid(UploadRecordShape {
        parent_fingerprint_bytes: 63,
        ..original
    }));
    assert!(!upload_record_shape_is_valid(UploadRecordShape {
        has_derived_digest: true,
        ..original
    }));

    let expected = UploadParentBinding {
        fingerprint: "parent-a",
        agent: "agt_a",
        binding_generation: 2,
    };
    let observed = ObservedParentBinding {
        fingerprint: "parent-a",
        agent: "agt_a",
        binding_generation: Some(2),
    };
    assert!(upload_parent_binding_matches(expected, observed));
    assert!(!upload_parent_binding_matches(
        expected,
        ObservedParentBinding {
            binding_generation: None,
            ..observed
        }
    ));
    assert!(!upload_parent_binding_matches(
        expected,
        ObservedParentBinding {
            agent: "agt_b",
            ..observed
        }
    ));

    let id = "att_a".to_string();
    let agent = "agt_a".to_string();
    let name = "recording.wav".to_string();
    let path = "/home/attachments/agt_a/att_a/recording.wav".to_string();
    let other_path = "/home/attachments/agt_b/att_a/recording.wav".to_string();
    let media_type = "audio/wav".to_string();
    let digest = "a".repeat(64);
    let receipt = AttachmentReceiptFields {
        id: &id,
        agent: &agent,
        name: &name,
        path: &path,
        size_bytes: 512,
        media_type: &media_type,
        digest: &digest,
    };
    assert!(exact_attachment_receipt(receipt, receipt));
    assert!(!exact_attachment_receipt(
        receipt,
        AttachmentReceiptFields {
            path: &other_path,
            ..receipt
        }
    ));
    assert!(!exact_attachment_receipt(
        receipt,
        AttachmentReceiptFields {
            size_bytes: 513,
            ..receipt
        }
    ));
    assert!(upload_size_matches(512, 512));
    assert!(!upload_size_matches(512, 511));
    assert!(upload_digest_matches("digest-a", "digest-a"));
    assert!(!upload_digest_matches("digest-a", "digest-b"));
    assert_eq!(
        admit_upload_body(512, 512, "digest-a", Some("digest-a")),
        Ok(())
    );
    assert_eq!(
        admit_upload_body(512, 511, "digest-a", Some("digest-a")),
        Err(UploadBodyConflict)
    );
    assert_eq!(
        admit_upload_body(512, 512, "digest-a", Some("digest-b")),
        Err(UploadBodyConflict)
    );
    assert_eq!(
        admit_upload_body(512, 511, "digest-a", None),
        Err(UploadBodyConflict)
    );
    assert_eq!(upload_action(true), UploadAction::RevalidateThenReplay);
    assert_eq!(
        upload_action(false),
        UploadAction::RevalidateThenWriteAndConfirm
    );
    assert_eq!(
        media_access_failure(MediaAccessObservation::RevalidationRequired),
        MediaAccessFailure::Unavailable
    );
    assert_eq!(
        media_access_failure(MediaAccessObservation::Refused),
        MediaAccessFailure::Forbidden
    );
    assert_eq!(
        media_writer_failure(AttachmentWriterFailure::RuntimeCapacity(6)),
        MediaWriterFailure::RuntimeCapacity(6)
    );
    assert_eq!(
        media_writer_failure::<u16>(AttachmentWriterFailure::Unsupported),
        MediaWriterFailure::NotReady
    );
    assert_eq!(
        media_writer_failure::<u16>(AttachmentWriterFailure::Resource(
            MediaAccessFailure::Forbidden
        )),
        MediaWriterFailure::Forbidden
    );
}

#[test]
fn artifact_policy_preserves_format_and_derived_text_limits() {
    use cma_conversation_service::media_continuations::{
        artifact_policy::{attachment_path_position_is_forbidden, supplement_label},
        protocol::{supplement_text, MediaArtifactClaim, MediaContinuationKind},
        MediaError,
    };

    for (kind, tag, suffix) in [
        (MediaContinuationKind::Original, "original", ""),
        (
            MediaContinuationKind::Transcript,
            "transcript",
            "\n\nTranscript:\n",
        ),
        (
            MediaContinuationKind::TextExcerpt,
            "text_excerpt",
            "\n\nText excerpt:\n",
        ),
    ] {
        let wire = serde_json::json!(tag);
        assert_eq!(kind.as_str(), tag);
        assert_eq!(supplement_label(kind), suffix);
        assert_eq!(serde_json::to_value(kind).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<MediaContinuationKind>(wire).unwrap(),
            kind
        );
    }

    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let artifact = MediaArtifactClaim {
        attachment_index: 31,
        kind: MediaContinuationKind::Transcript,
        content_sha256: digest.into(),
        source_sha256: "a".repeat(64),
        name: "clip.wav".into(),
        media_type: "audio/wav".into(),
        size_bytes: 20_971_520,
        text_sha256: None,
    };
    assert_eq!(
        supplement_text(&artifact, "/home/attachments/agt_a/clip.wav", "abc").unwrap(),
        concat!(
            "Attachment available: clip.wav\n",
            "Path: /home/attachments/agt_a/clip.wav\n",
            "Media type: audio/wav\n",
            "Size: 20971520 bytes\n",
            "Source SHA-256: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\n",
            "Transcript:\nabc"
        )
    );
    assert!(matches!(
        artifact.validate_derived_text("abd"),
        Err(MediaError::Invalid)
    ));
    assert!(matches!(
        artifact.validate_derived_text(" \t"),
        Err(MediaError::Invalid)
    ));
    assert!(matches!(
        artifact.original().validate_derived_text("abc"),
        Err(MediaError::Invalid)
    ));
    assert!(artifact.original().validate_derived_text("").is_ok());
    let long_text = "a".repeat(65_536);
    let bounded = MediaArtifactClaim {
        content_sha256: "bf718b6f653bebc184e1479f1935b8da974d701b893afcf49e701f3e2f9f9c5a".into(),
        ..artifact.clone()
    };
    assert!(bounded.validate_derived_text(&long_text).is_ok());
    assert!(matches!(
        bounded.validate_derived_text(&(long_text + "a")),
        Err(MediaError::Invalid)
    ));
    for (name_bytes, mime_bytes, valid) in [(120, 127, true), (121, 127, false), (120, 128, false)]
    {
        let bounded = MediaArtifactClaim {
            name: "a".repeat(name_bytes),
            media_type: format!("audio/{}", "a".repeat(mime_bytes - 6)),
            ..artifact.clone()
        };
        assert_eq!(bounded.validate().is_ok(), valid);
    }
    let wrong_original = MediaArtifactClaim {
        kind: MediaContinuationKind::Original,
        ..artifact.clone()
    };
    assert!(matches!(
        wrong_original.validate(),
        Err(MediaError::Invalid)
    ));
    for (name, media_type) in [
        (".hidden", "audio/wav"),
        ("", "audio/wav"),
        ("clip.wav", "audio/"),
        ("clip.wav", "audio/wav/other"),
    ] {
        let bad = MediaArtifactClaim {
            name: name.into(),
            media_type: media_type.into(),
            ..artifact.clone()
        };
        assert!(matches!(bad.validate(), Err(MediaError::Invalid)));
    }
    for path in [
        "/home/attachments/../clip.wav",
        "/home/attachments/agt_a/.",
        "/home/attachments/agt_a/\u{85}clip.wav",
        "/home/attachments/agt_a/\u{7f}clip.wav",
        "/home/other/clip.wav",
    ] {
        assert!(matches!(
            supplement_text(&artifact, path, "abc"),
            Err(MediaError::Invalid)
        ));
    }
    assert!(supplement_text(&artifact, "/home/attachments/a..b/clip.wav", "abc").is_ok());
    let path = format!("/home/attachments/{}", "a".repeat(1006));
    assert!(supplement_text(&artifact, &path, "abc").is_ok());
    assert!(matches!(
        supplement_text(&artifact, &(path + "a"), "abc"),
        Err(MediaError::Invalid)
    ));
    assert!(attachment_path_position_is_forbidden(b"/../a", 1));
    assert!(!attachment_path_position_is_forbidden(b"/..a", 1));
}

#[test]
fn continuation_checks_bind_the_completed_upload() {
    use cma_conversation_service::media_continuations::{
        continuation_policy::*, protocol::MediaContinuationKind,
    };

    let name = "sample.wav".to_string();
    let media_type = "audio/wav".to_string();
    let source_digest = "original".to_string();
    let file = OriginalFile {
        index: 1,
        name: &name,
        media_type: &media_type,
        size_bytes: 32,
        source_digest: &source_digest,
    };
    let artifact = StoredArtifact {
        file,
        original: true,
        content_digest: "original",
        text_digest: None,
    };
    assert!(matches_original_artifact(file, artifact));
    assert!(!matches_original_artifact(
        file,
        StoredArtifact {
            content_digest: "different",
            ..artifact
        }
    ));
    let retained = StoredSource {
        has_receipt: true,
        parent_fingerprint: "parent",
        binding_generation: 4,
        source_generation: Some(2),
        source_expires_at: 91,
    };
    let source = SourceWindow {
        generation: Some(2),
        expires_at: 91,
    };
    let exact = ContinuationSource::Resume {
        binding_generation: 4,
        source,
    };
    let stale = ContinuationSource::Resume {
        binding_generation: 3,
        source,
    };
    assert_eq!(
        continuation_readiness(retained, exact),
        ContinuationReadiness::Ready
    );
    assert_eq!(
        continuation_readiness(retained, stale),
        ContinuationReadiness::Forbidden
    );
    assert_eq!(
        continuation_readiness(
            retained,
            ContinuationSource::Resume {
                source: SourceWindow {
                    expires_at: 92,
                    ..source
                },
                binding_generation: 4,
            }
        ),
        ContinuationReadiness::Forbidden
    );
    let wrong_parent = ContinuationSource::Supplement {
        parent_fingerprint: "other",
        source,
    };
    assert_eq!(
        continuation_readiness(retained, wrong_parent),
        ContinuationReadiness::Conflict
    );
    assert_eq!(
        continuation_readiness(
            StoredSource {
                has_receipt: false,
                ..retained
            },
            wrong_parent
        ),
        ContinuationReadiness::NotReady
    );
    assert_eq!(
        artifact_slot("1", MediaContinuationKind::Transcript),
        "1:transcript"
    );
    assert!(artifact_slot_matches(
        "1",
        MediaContinuationKind::Transcript,
        "1:transcript"
    ));
    assert!(!artifact_slot_matches(
        "1",
        MediaContinuationKind::Transcript,
        "1:original"
    ));
    assert!(supplement_index_matches(1, 1));
    assert!(!supplement_index_matches(1, 2));
    assert!(rendered_digest_matches(Some("abc"), "abc"));
    assert!(!rendered_digest_matches(None, "abc"));
    let mut text = "first".to_string();
    assert!(append_continuation_text(&mut text, Some("second")));
    assert!(!append_continuation_text(&mut text, None));
    assert!(append_continuation_text(&mut text, Some("third")));
    assert_eq!(text, "firstsecondthird");
    assert!(retry_source_guard(SourceGuardFailure::NotReady));
    assert!(retry_source_guard(SourceGuardFailure::Unavailable));
    assert!(!retry_source_guard(SourceGuardFailure::Refused));
}

#[test]
fn upload_source_retries_only_unavailable_evidence() {
    use cma_conversation_service::media_continuations::continuation_policy::{
        retry_upload_source_guard, SourceGuardFailure,
    };

    assert!(retry_upload_source_guard(SourceGuardFailure::Unavailable));
    assert!(!retry_upload_source_guard(SourceGuardFailure::NotReady));
    assert!(!retry_upload_source_guard(SourceGuardFailure::Refused));
}

#[test]
fn media_upload_record_rejects_a_different_original_or_receipt() {
    use cma_conversation_service::media_continuations::{
        protocol::{MediaArtifactClaim, MediaContinuationKind},
        MediaError, MediaUploadRecord,
    };
    use layer2_core::{ids::AgentCommandId, AgentId};

    let record = MediaUploadRecord {
        id: "att_b60d9117dab99fe6aa50e0beaa840012347dfe346eb7d08f71300c3ac858f232".into(),
        parent_command_id: AgentCommandId("cmd_original".into()),
        parent_fingerprint: "a".repeat(64),
        agent_id: AgentId("agt_a".into()),
        binding_generation: 4,
        source_generation: None,
        source_expires_at: 200,
        artifact: MediaArtifactClaim {
            attachment_index: 0,
            kind: MediaContinuationKind::Original,
            content_sha256: "b".repeat(64),
            source_sha256: "b".repeat(64),
            name: "original.wav".into(),
            media_type: "audio/wav".into(),
            size_bytes: 32,
            text_sha256: None,
        },
        receipt: None,
    };
    assert!(record.validate().is_ok());
    let complete = MediaUploadRecord {
        receipt: Some(record.expected_receipt()),
        ..record.clone()
    };
    assert!(complete.validate().is_ok());
    let mut bad_receipt = record.expected_receipt();
    bad_receipt.path = "/home/attachments/agt_b/other.wav".into();
    let invalid = [
        MediaUploadRecord {
            id: "another_upload".into(),
            ..record.clone()
        },
        MediaUploadRecord {
            parent_fingerprint: "a".repeat(63),
            ..record.clone()
        },
        MediaUploadRecord {
            binding_generation: 0,
            ..record.clone()
        },
        MediaUploadRecord {
            source_generation: Some(0),
            ..record.clone()
        },
        MediaUploadRecord {
            source_expires_at: 0,
            ..record.clone()
        },
        MediaUploadRecord {
            artifact: MediaArtifactClaim {
                text_sha256: Some("c".repeat(64)),
                ..record.artifact.clone()
            },
            ..record.clone()
        },
        MediaUploadRecord {
            receipt: Some(bad_receipt),
            ..record
        },
    ];
    for invalid in invalid {
        assert!(matches!(invalid.validate(), Err(MediaError::Conflict)));
    }
}

#[test]
fn body_intake_boundaries() {
    use cma_conversation_service::body_intake::{
        body_reservation, retained_charge, reusable_charge,
    };

    assert!(reusable_charge(0, 0));
    assert!(reusable_charge(4, 4));
    assert!(!reusable_charge(5, 4));
    assert_eq!(body_reservation(None, 9), 9);
    assert_eq!(body_reservation(Some(0), 9), 0);
    assert_eq!(body_reservation(Some(3), 9), 3);
    assert_eq!(body_reservation(Some(10), 9), 9);
    assert_eq!(body_reservation(Some(u64::MAX), 9), 9);
    assert_eq!(retained_charge(4, 3), Some(3));
    assert_eq!(retained_charge(4, 4), Some(4));
    assert_eq!(retained_charge(4, 5), None);
    assert_eq!(retained_charge(0, 0), Some(0));
}

#[test]
fn relay_write_precondition_boundaries() {
    use axum::{
        http::{HeaderValue, Method, StatusCode},
        response::IntoResponse,
    };
    use cma_conversation_service::file_write::{conditional_edit, eligible, refusal, write_route};

    let prior = "aA19".repeat(16);
    let good = serde_json::json!({"expected_sha256": prior, "unused": 1}).to_string();
    let route = "/api/v1/agents/a/files";
    assert!(eligible(route, &Method::POST, good.as_bytes()));
    assert!(write_route(b"POST", b"/api/v1/agents//files"));
    assert!(write_route(b"POST", b"/api/v1/agents/a%2Fb/files"));
    assert!(!write_route(b"POST", b"/api/v1/agents/a/files/"));
    assert!(!write_route(b"POST", b"/api/v1/agents/a/b/files"));
    assert!(!write_route(b"POST", b"/api/v1/agents/a/FILES"));
    assert!(!write_route(b"POST", b"/api/v2/agents/a/files"));
    assert!(!write_route(b"post", route.as_bytes()));
    assert!(!eligible(route, &Method::PUT, good.as_bytes()));
    assert!(!eligible(route, &Method::POST, b"{"));
    assert!(!eligible(
        route,
        &Method::POST,
        br#"{"directory":false,"directory":false}"#
    ));
    assert!(!eligible(
        route,
        &Method::POST,
        serde_json::json!({"expected_sha256": prior, "directory": true})
            .to_string()
            .as_bytes()
    ));
    assert!(!eligible(
        route,
        &Method::POST,
        br#"{"expected_sha256":null}"#
    ));
    assert!(!eligible(route, &Method::POST, br#"{"directory":false}"#));
    assert!(!eligible(route, &Method::POST, br#"{"expected_sha256":1}"#));
    let escaped = format!(r#"{{"expected_sha256":"\u0061{}"}}"#, "f".repeat(63));
    assert!(!eligible(route, &Method::POST, escaped.as_bytes()));
    assert!(!conditional_edit(true, Some(prior.as_bytes())));
    assert!(!conditional_edit(false, None));
    assert!(!conditional_edit(false, Some(&[b'a'; 63])));
    assert!(!conditional_edit(false, Some(&[b'a'; 65])));
    let mut invalid = [b'F'; 64];
    invalid[63] = b'G';
    assert!(!conditional_edit(false, Some(&invalid)));
    assert!(conditional_edit(false, Some(&[b'9'; 64])));
    assert!(conditional_edit(false, Some(&[b'F'; 64])));

    let mut prior_refusal = (StatusCode::SERVICE_UNAVAILABLE, "owner unavailable").into_response();
    prior_refusal.headers_mut().append(
        "x-cma-file-write-not-entered",
        HeaderValue::from_static("old-owner-receipt"),
    );
    let response = refusal(
        prior_refusal,
        HeaderValue::from_static("fixture-owner-receipt"),
    );
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers()["x-cma-file-write-not-entered"],
        "fixture-owner-receipt"
    );
    assert_eq!(response.headers().get_all("x-cma-file-write-not-entered").iter().count(), 1);
}

#[test]
fn recovery_observation_boundaries() {
    use cma_conversation_service::capacity::{
        active_entry, active_watermark, can_observe_attachment, recovery_attachment_is_active,
    };

    assert!(!can_observe_attachment(0, 7));
    assert!(!can_observe_attachment(3, 0));
    assert!(can_observe_attachment(u64::MAX, u64::MAX));
    assert!(!active_watermark(3, 7, None));
    assert!(!active_watermark(3, 7, Some((3, 7, true))));
    assert!(!active_watermark(3, 7, Some((3, 8, false))));
    assert!(!active_watermark(3, 7, Some((4, 7, false))));
    assert!(active_watermark(3, 7, Some((3, 7, false))));
    assert!(!active_entry("a", 3, 7, None));
    for stale in [
        ("b", 3, 7, true, false),
        ("a", 2, 7, true, false),
        ("a", 3, 6, true, false),
        ("a", 3, 7, false, false),
        ("a", 3, 7, true, true),
    ] {
        assert!(!active_entry("a", 3, 7, Some(stale)));
    }
    assert!(active_entry("a", 3, 7, Some(("a", 3, 7, true, false))));
    assert!(!recovery_attachment_is_active(
        "a",
        0,
        7,
        || panic!("zero generation took lock"),
        |_: &()| None,
        |_| None
    ));
    assert!(!recovery_attachment_is_active(
        "a",
        3,
        7,
        || (),
        |_| Some((3, 8, false)),
        |_| panic!("stale reader checked entry")
    ));
    assert!(!recovery_attachment_is_active(
        "a",
        3,
        7,
        || (),
        |_| Some((3, 7, false)),
        |_| None
    ));
}

#[tokio::test]
async fn attachment_observation_checks_the_task_within_one_snapshot() {
    use cma_conversation_service::capacity::recovery_attachment_is_active;

    let task = tokio::spawn(std::future::pending::<()>());
    let snapshot = std::sync::Mutex::new((String::from("a"), task.abort_handle()));
    let observe = || {
        recovery_attachment_is_active(
            "a",
            3,
            7,
            || snapshot.lock().unwrap(),
            |_| Some((3, 7, false)),
            |state| Some((state.0.as_str(), 3, 7, true, &state.1)),
        )
    };
    assert!(observe());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(!observe());
}

#[test]
fn ingress_boundaries() {
    use cma_conversation_service::ingress::{
        eligible_proof, forwarded_header, preserve_body_budget, preview_reuse, refused_observer,
        wire_header_source,
    };

    for name in ["authorization", "cookie", "last-event-id", "x-cma-custom", "x-nyxid-identity-token"] {
        assert!(forwarded_header(name));
    }
    for name in ["x-cma-agent-manager-relay", "x-other", "Cookie", "x-cma"] {
        assert!(!forwarded_header(name));
    }
    assert_eq!(wire_header_source(Some("wire"), "live"), "wire");
    assert_eq!(wire_header_source(None, "live"), "live");

    assert!(eligible_proof(1, 4096));
    assert!(!eligible_proof(1, 4097));
    assert!(!eligible_proof(0, 0));
    assert!(!eligible_proof(2, 4096));
    assert!(preview_reuse(0));
    assert!(!preview_reuse(1));
    assert!(!preview_reuse(2));
    for (mixed, observation, observer) in [
        (true, true, false),
        (true, false, false),
        (false, false, false),
        (false, true, true),
    ] {
        assert_eq!(refused_observer(mixed, observation), observer);
        assert_eq!(preserve_body_budget(true, mixed, observation), !observer);
        assert!(!preserve_body_budget(false, mixed, observation));
    }
}

#[tokio::test]
async fn audit_refuses_duplicate_or_oversize_proof_before_reserving_any_bytes() {
    use axum::{body::Body, extract::Request};
    use cma_conversation_service::ingress::classify_audit_hop;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    let pool = Arc::new(Semaphore::new(1));
    for values in [
        vec![],
        vec!["x".repeat(4097)],
        vec!["one".into(), "two".into()],
    ] {
        let mut request = Request::builder();
        for value in values {
            request = request.header("x-fixture-proof", value);
        }
        let (returned, signed) = classify_audit_hop(
            request.body(Body::from("abcdefgh")).unwrap(),
            "x-fixture-proof",
            |_| panic!("unexpected route lookup"),
            |_, _, _| panic!("unexpected transport verification"),
        )
        .await
        .unwrap();
        assert!(!signed);
        assert_eq!(
            axum::body::to_bytes(returned.into_body(), 8).await.unwrap(),
            "abcdefgh"
        );
    }
    let request = Request::builder()
        .header("x-fixture-proof", "wire")
        .body(Body::from("x"))
        .unwrap();
    let (returned, signed) = classify_audit_hop(
        request,
        "x-fixture-proof",
        |_| (false, 1, &pool, false),
        |proof, parts, bytes| {
            assert_eq!(proof, "wire");
            assert_eq!(parts.method, axum::http::Method::GET);
            assert_eq!(&bytes[..], b"x");
            true
        },
    )
    .await
    .unwrap();
    assert!(signed);
    assert_eq!(pool.available_permits(), 0);
    drop(returned);
    assert_eq!(pool.available_permits(), 1);
}

#[test]
fn observation_control_boundaries() {
    use axum::{body::Body, extract::Request};
    use cma_conversation_service::observation_control::{
        approval_reply, bounded_replay, events_route, finite_agui_replay, follow_key,
        inspect_reply, observer_refusal, resume_items,
    };

    let run = Request::post("/api/v1/agui/run")
        .body(Body::empty())
        .unwrap();
    assert!(approval_reply(&run, br#"{"resume":[null]}"#));
    for input in [r#"{"resume":[]}"#, r#"{"resume":true}"#, "{}", "{"] {
        assert!(!approval_reply(&run, input.as_bytes()));
    }
    assert!(!resume_items(None));
    assert!(!resume_items(Some(0)));
    assert!(resume_items(Some(1)));
    assert!(follow_key("follow"));
    assert!(!follow_key("Follow"));
    let path = "/api/v1/agui/events";
    for (query, allowed) in [
        ("follow=false", true),
        ("fo%6Clow=%66alse", true),
        ("follow=false&follow=false", false),
        ("follow=false&follow=", false),
        ("follow=FALSE", false),
        ("Follow=false", false),
    ] {
        let request = Request::get(format!("{path}?{query}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(finite_agui_replay(&request), allowed, "{query}");
    }
    assert!(events_route("GET", path));
    assert!(bounded_replay(Some("false"), None));
    assert!(!events_route("POST", path));
    assert!(inspect_reply(429));
    assert!(!inspect_reply(428));
    assert!(!inspect_reply(430));
    assert!(observer_refusal(Some("relay_observer_capacity_exhausted")));
    assert!(!observer_refusal(Some("input_rate_limited")));
    assert!(!observer_refusal(None));
}

#[test]
fn ownership_projection_keeps_all_original_fields() {
    let agent = "agent A".to_owned();
    let instance = "instance B".to_owned();
    assert_eq!(
        cma_conversation_service::ownership::borrow_owner_stamp(&agent, &instance, 17, 3),
        ("agent A", "instance B", 17, 3),
    );
}

#[test]
fn ownership_boundaries() {
    use cma_conversation_service::ownership::{
        attachment_owner_plan, exact_owner, local_owner, recording_owner, recording_target,
        AttachmentOwner,
    };
    let token = ("a", "one", 3, 7);
    assert!(exact_owner(token, Some(token)));
    assert!(!exact_owner(token, None));
    for changed in [
        ("b", "one", 3, 7),
        ("a", "two", 3, 7),
        ("a", "one", 4, 7),
        ("a", "one", 3, 8),
    ] {
        assert!(!exact_owner(token, Some(changed)));
    }
    assert!(local_owner("a", "one", token));
    assert!(!local_owner("a", "two", token));
    assert!(!local_owner("b", "one", token));
    assert!(recording_owner(token, Some(token), true));
    assert!(!recording_owner(token, Some(token), false));
    assert!(!recording_owner(token, Some(("a", "one", 4, 7)), true));
    assert_eq!(
        attachment_owner_plan("a", None, None, false, false),
        AttachmentOwner::Local
    );
    assert_eq!(
        attachment_owner_plan("a", Some("one"), None, true, true),
        AttachmentOwner::Refuse
    );
    assert_eq!(
        attachment_owner_plan("a", Some("one"), Some(token), true, false),
        AttachmentOwner::Refuse
    );
    assert_eq!(
        attachment_owner_plan("a", Some("one"), Some(token), false, true),
        AttachmentOwner::Refuse
    );
    assert_eq!(
        attachment_owner_plan("a", Some("one"), Some(token), true, true),
        AttachmentOwner::Owned
    );
    assert!(recording_target("a", 3, Some(("a", 3, true, false))));
    assert!(!recording_target("a", 3, None));
    for invalid in [
        ("b", 3, true, false),
        ("a", 4, true, false),
        ("a", 3, false, false),
        ("a", 3, true, true),
    ] {
        assert!(!recording_target("a", 3, Some(invalid)));
    }
}

#[tokio::test]
async fn detach_checks_both_tables_and_keeps_the_next_owner() {
    use cma_conversation_service::ownership::{
        attachment_owner, detach_owner, owned_target_is_recording,
    };
    use layer2_core::{
        agent_ownership::{Authority, OwnershipToken},
        AgentId,
    };
    use std::{collections::HashMap, time::Duration};
    use tokio::time::Instant;

    let id = AgentId::generate();
    let token = OwnershipToken {
        agent_id: id.clone(),
        instance_id: "one".to_owned(),
        epoch: 3,
        protocol: 7,
    };
    let next = OwnershipToken {
        epoch: 4,
        ..token.clone()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let owner = Authority::new(token.clone(), deadline);
    let successor = Authority::new(next, deadline);
    let task = tokio::spawn(std::future::pending::<()>());
    let handle = task.abort_handle();
    assert!(attachment_owner(None, &id).unwrap().is_none());
    assert!(owned_target_is_recording(
        "t",
        3,
        &token,
        Some(("t", 3, true, &handle, Some(&owner)))
    ));
    assert!(!owned_target_is_recording(
        "t",
        3,
        &token,
        Some(("t", 3, true, &handle, Some(&successor)))
    ));
    let mut entries = HashMap::from([(id.clone(), owner.clone())]);
    let mut staged = HashMap::from([(id.clone(), successor.clone())]);
    detach_owner(
        &mut entries,
        &mut staged,
        &token,
        |item| Some(item.as_ref()),
        drop,
    );
    assert!(entries.is_empty());
    assert_eq!(staged[&id].token.epoch, 4);
    staged.insert(id.clone(), owner);
    detach_owner(
        &mut entries,
        &mut staged,
        &token,
        |item| Some(item.as_ref()),
        drop,
    );
    assert!(staged.is_empty());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}

#[test]
fn public_streams_boundaries() {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use cma_conversation_service::public_streams::{
        bounded_limit, charge_stream, continue_frames, StreamBudget,
    };

    let denied = || StatusCode::TOO_MANY_REQUESTS.into_response();
    let unlimited = StreamBudget::new(0, denied);
    assert!(!bounded_limit(0));
    assert!(unlimited.available().is_none());
    assert!(unlimited.reserve().is_none());
    assert!(bounded_limit(1));
    let one = StreamBudget::new(1, denied);
    let first = one.reserve().unwrap().unwrap();
    assert_eq!(one.available(), Some(0));
    assert!(one.reserve().unwrap().is_err());
    drop(first);
    assert_eq!(one.available(), Some(1));

    for path in [
        "/api/v1/agui/events",
        "/api/v1/agui/launches/{id}/events",
        "/api/v2/agents/{agent_id}/events",
        "/api/v2/responses/{response_id}/events",
    ] {
        assert!(charge_stream("HEAD", Some(path)));
        assert!(charge_stream("GET", Some(path)));
        assert!(!charge_stream("POST", Some(path)));
    }
    for path in [
        "/api/v1/agui/run",
        "/api/v1/responses",
        "/api/v2/responses",
        "/api/v2/agents/{agent_id}/responses",
    ] {
        assert!(charge_stream("POST", Some(path)));
        assert!(!charge_stream("HEAD", Some(path)));
        assert!(!charge_stream("GET", Some(path)));
    }
    assert!(!charge_stream("GET", None));
    assert!(!charge_stream("GET", Some("/api/v2/agents/abc/events")));
    assert!(!charge_stream("HEAD", Some("/api/v1/agui/events/")));
    assert!(!charge_stream("get", Some("/api/v1/agui/events")));
    assert_eq!(continue_frames(true, 7), Some(7));
    assert_eq!(continue_frames(false, 7), None);
}

#[test]
fn public_stream_frame_keeps_original_item_and_permit() {
    use cma_conversation_service::public_streams::retained_frame;

    assert_eq!(retained_frame(Some(Ok::<_, &str>("data")), 21), Some((Ok("data"), Some(21))));
    assert_eq!(retained_frame(Some(Err::<&str, _>("failed")), 21), Some((Err("failed"), None)));
    assert_eq!(retained_frame(None::<Result<&str, &str>>, 21), None);
}

#[tokio::test]
async fn public_stream_permit_is_released_when_a_frame_fails() {
    use axum::{body::{Body, Bytes}, http::StatusCode, response::IntoResponse};
    use cma_conversation_service::public_streams::{retain, StreamBudget};
    use http_body_util::BodyExt;

    let budget = StreamBudget::new(1, || StatusCode::TOO_MANY_REQUESTS.into_response());
    let permit = budget.reserve().unwrap().unwrap();
    let source = Body::from_stream(futures_util::stream::iter([
        Ok(Bytes::from_static(b"first")),
        Err(std::io::Error::other("sample stream failure")),
    ]));
    let mut output = retain(source, permit);
    let data = output.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(data, Bytes::from_static(b"first"));
    assert_eq!(budget.available(), Some(0));
    assert!(output.frame().await.unwrap().is_err());
    assert_eq!(budget.available(), Some(1));
    assert!(output.frame().await.is_none());
}

#[test]
fn handoff_checks_owner_before_request_dispatch() {
    use cma_conversation_service::handoff_recovery::{after_access, before_access, RecoveryAction};

    assert_eq!(before_access(false), RecoveryAction::OwnerNotReady);
    assert_eq!(before_access(true), RecoveryAction::CheckAccess);
    assert_eq!(after_access(false, false), RecoveryAction::ReturnRefusal);
    assert_eq!(after_access(false, true), RecoveryAction::ReturnRefusal);
    assert_eq!(after_access(true, false), RecoveryAction::DispatchRead);
    assert_eq!(after_access(true, true), RecoveryAction::DispatchEdit);
}

#[tokio::test(start_paused = true)]
async fn recovery_observes_effect_order_and_retains_each_outcome_until_the_original_deadline() {
    use axum::{
        body::Body,
        extract::Request,
        http::StatusCode,
        middleware::{from_fn, Next},
        response::{IntoResponse, Response},
        routing::get,
        Router,
    };
    use cma_conversation_service::handoff_recovery::{Recovery, RecoveryPort};
    use layer2_core::sandbox::agent_filesystem::FileWriteTarget;
    use std::sync::{Arc, Mutex};
    use tokio::time::{Duration, Instant};
    use tower::ServiceExt;

    struct Destination {
        ready: bool,
        allowed: bool,
        stall: bool,
        deadline: Instant,
        events: Arc<Mutex<Vec<&'static str>>>,
    }

    impl RecoveryPort for Destination {
        type Permit = u32;

        fn ready(&self) -> bool {
            self.events.lock().unwrap().push("ready");
            self.ready
        }

        fn authorize<'a>(
            &'a self,
            _: &'a Request,
        ) -> futures_util::future::BoxFuture<'a, Result<Option<FileWriteTarget>, Response>>
        {
            self.events.lock().unwrap().push("authorize");
            Box::pin(async move {
                if self.stall {
                    return std::future::pending().await;
                }
                if self.allowed {
                    Ok(None)
                } else {
                    Err(StatusCode::FORBIDDEN.into_response())
                }
            })
        }

        fn unavailable(&self) -> Response {
            self.events.lock().unwrap().push("unavailable");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }

        fn deadline_elapsed(&self) -> Response {
            self.events.lock().unwrap().push("deadline");
            StatusCode::GATEWAY_TIMEOUT.into_response()
        }

        fn record(&self, status: Option<StatusCode>) {
            self.events
                .lock()
                .unwrap()
                .push(if status.is_some() { "finish" } else { "start" });
        }

        fn retain(&self, response: Response, permit: u32, deadline: Instant) -> Response {
            assert_eq!(permit, 37);
            assert_eq!(deadline, self.deadline);
            self.events.lock().unwrap().push("retain");
            response
        }
    }

    for (ready, allowed, stall, status, event) in [
        (
            false,
            true,
            false,
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
        ),
        (true, false, false, StatusCode::FORBIDDEN, "authorize"),
        (true, true, false, StatusCode::OK, "handler"),
        (true, true, true, StatusCode::GATEWAY_TIMEOUT, "deadline"),
    ] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let trace = events.clone();
        let deadline = Instant::now() + Duration::from_millis(100);
        let port = Arc::new(Destination {
            ready,
            allowed,
            stall,
            deadline,
            events: events.clone(),
        });
        let handler = Router::new()
            .route(
                "/",
                get(move || async move {
                    trace.lock().unwrap().push("handler");
                    StatusCode::OK
                }),
            )
            .layer(from_fn(move |request: Request, next: Next| {
                let endpoint = port.clone();
                async move {
                    Recovery {
                        permit: 37u32,
                        deadline,
                        write_target: None,
                    }
                    .run(endpoint.as_ref(), request, next)
                    .await
                }
            }));
        let response = handler.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), status);
        let recorded = events.lock().unwrap();
        let expected = if !ready {
            vec!["start", "ready", "unavailable", "finish", "retain"]
        } else if !allowed {
            vec!["start", "ready", "authorize", "finish", "retain"]
        } else {
            vec!["start", "ready", "authorize", event, "finish", "retain"]
        };
        assert_eq!(*recorded, expected);
    }
}

#[test]
fn file_read_boundaries() {
    use axum::{
        http::{HeaderMap, Method, StatusCode},
        response::IntoResponse,
    };
    use cma_conversation_service::file_read::{
        can_consider_handoff, confirms_handoff, destination_changed, eligible, read_route,
        read_scope, refusal, reported, reported_handoff,
    };

    for operation in ["files/tree", "files/content", "files/download"] {
        assert!(read_route("HEAD", Some(operation)));
        assert!(eligible(
            &format!("/api/v1/agents/a/{operation}"),
            &Method::GET
        ));
        assert!(!read_route("POST", Some(operation)));
    }
    assert!(!read_route("GET", None));
    assert!(eligible("/api/v1/agents//files/content", &Method::HEAD));
    assert!(!eligible("/api/v1/agents/a/b/files/content", &Method::GET));
    assert!(!eligible("/api/v1/agents/a/files/tree/", &Method::HEAD));
    assert!(!eligible("/other/a/files/tree", &Method::GET));
    assert!(destination_changed("owner_missing", None));
    assert!(destination_changed("owner_member_unavailable", None));
    assert!(!destination_changed("owner_lookup_unavailable", None));
    assert!(destination_changed(
        "authority_changed",
        Some("resolved_owner_token")
    ));
    assert!(!destination_changed(
        "authority_changed",
        Some("local_acquire_error")
    ));
    assert!(!destination_changed(
        "peer_signature",
        Some("lease_deadline")
    ));
    assert!(can_consider_handoff(true, Some(0), 1));
    assert!(!can_consider_handoff(false, Some(0), 1));
    assert!(!can_consider_handoff(true, None, 1));
    assert!(!can_consider_handoff(true, Some(1), 1));
    assert!(!can_consider_handoff(true, Some(0), 0));
    assert!(!can_consider_handoff(true, Some(0), 2));
    assert!(confirms_handoff(true, "a", "a", "p", "p", 1, 1));
    assert!(!confirms_handoff(false, "a", "a", "p", "p", 1, 1));
    assert!(!confirms_handoff(true, "a", "b", "p", "p", 1, 1));
    assert!(!confirms_handoff(true, "a", "a", "p", "q", 1, 1));
    assert!(!confirms_handoff(true, "a", "a", "p", "p", 1, 2));
    assert!(reported_handoff(Some("1"), 1));
    assert!(!reported_handoff(Some("1"), 2));
    assert!(!reported_handoff(Some("01"), 1));
    assert!(read_scope(true));
    assert!(!read_scope(false));
    let mut headers = HeaderMap::new();
    assert!(!reported(&headers));
    headers.insert("x-cma-file-owner-handoff", "1".parse().unwrap());
    assert!(reported(&headers));
    headers.append("x-cma-file-owner-handoff", "1".parse().unwrap());
    assert!(!reported(&headers));
    let mut prior_refusal = StatusCode::SERVICE_UNAVAILABLE.into_response();
    prior_refusal.headers_mut().insert("x-cma-file-owner-handoff", "0".parse().unwrap());
    let refused = refusal(prior_refusal);
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()["x-cma-file-owner-handoff"], "1");
}

#[test]
fn title_service_checks_holder_and_retained_authority() {
    use cma_conversation_service::title_service::rules::{
        title_holder, title_plan, TitleEvidence, TitleMode, TitlePlan,
    };

    for blank in ["", " \t\n", "\u{2003}"] {
        assert!(!title_holder(blank));
    }
    assert!(title_holder("a"));
    assert!(title_holder(&"é".repeat(128)));
    assert!(!title_holder(&"é".repeat(129)));
    let context = 3u32;
    let generator = 4u16;
    let title = 7u64;
    for mode in [TitleMode::Generate, TitleMode::FallbackOnly] {
        assert!(
            title_plan(
                mode,
                TitleEvidence::Retained(Some(&title)),
                None::<&u32>,
                None::<&u16>
            ) == TitlePlan::Publish(&title)
        );
    }
    for evidence in [TitleEvidence::<u64>::Retained(None), TitleEvidence::Unknown] {
        assert!(
            title_plan(
                TitleMode::Generate,
                evidence,
                Some(&context),
                Some(&generator)
            ) == TitlePlan::Refuse
        );
        assert!(
            title_plan(
                TitleMode::FallbackOnly,
                evidence,
                Some(&context),
                Some(&generator)
            ) == TitlePlan::Fallback { settle: true }
        );
    }
    assert!(
        title_plan(
            TitleMode::Generate,
            TitleEvidence::<u64>::Ready,
            Some(&context),
            Some(&generator)
        ) == TitlePlan::Custody(&context, &generator)
    );
    assert!(
        title_plan(
            TitleMode::Generate,
            TitleEvidence::<u64>::Legacy,
            Some(&context),
            Some(&generator)
        ) == TitlePlan::Legacy(&context, &generator)
    );
    assert!(
        title_plan(
            TitleMode::Generate,
            TitleEvidence::<u64>::Ready,
            Some(&context),
            None::<&u16>
        ) == TitlePlan::Fallback { settle: false }
    );
    assert!(
        title_plan(
            TitleMode::Generate,
            TitleEvidence::<u64>::Legacy,
            None::<&u32>,
            Some(&generator)
        ) == TitlePlan::Fallback { settle: false }
    );
}

#[test]
fn title_transcript_requires_the_original_store_evidence() {
    use cma_conversation_service::title_service::rules::title_transcript;

    assert_eq!(title_transcript(Some("original transcript")), Ok("original transcript"));
    assert_eq!(title_transcript::<&str>(None), Err(()));
}

#[test]
fn title_service_checks_retry_and_dispatch_order() {
    use cma_conversation_service::title_service::rules::{
        title_completion, title_preparation, title_replaced, title_retry, title_step,
        AgentTitleOutcome, TitleAttempt, TitleOrigin, TitlePrepared, TitlePublication, TitleRetry,
        TitleStage, TitleStep,
    };

    assert!(
        title_retry(
            TitleAttempt::<u64, u16>::Failed {
                budget: Some(9),
                permanent: true
            },
            3
        ) == TitleRetry::Budget(9)
    );
    assert!(
        title_retry(TitleAttempt::<u64, u16>::Received(Some(11)), 3) == TitleRetry::Publish(11)
    );
    assert!(title_retry(TitleAttempt::<u64, u16>::TimedOut, 2) == TitleRetry::Readback);
    assert!(title_retry(TitleAttempt::<u64, u16>::TimedOut, 3) == TitleRetry::Settle);
    assert!(title_retry(TitleAttempt::<u64, u16>::Received(None), 3) == TitleRetry::Settle);
    assert!(
        title_retry(
            TitleAttempt::<u64, u16>::Failed {
                budget: None,
                permanent: true
            },
            1
        ) == TitleRetry::Settle
    );
    assert!(title_preparation(Err::<u64, _>(Some(13u16))) == TitlePrepared::Budget(13));
    assert!(title_preparation(Err::<u64, Option<u16>>(None)) == TitlePrepared::Unavailable);
    assert!(title_preparation(Ok::<_, Option<u16>>(23u64)) == TitlePrepared::Ready(23));
    assert!(!title_replaced(None));
    assert!(!title_replaced(Some(TitleOrigin::Fallback)));
    assert!(title_replaced(Some(TitleOrigin::User)));
    assert!(title_replaced(Some(TitleOrigin::Generated)));
    for stage in [TitleStage::Begin, TitleStage::Validate, TitleStage::Accept] {
        assert!(title_step(stage, false) == TitleStep::Stop);
    }
    assert!(title_step(TitleStage::Begin, true) == TitleStep::Validate);
    assert!(title_step(TitleStage::Validate, true) == TitleStep::Dispatch);
    assert!(title_step(TitleStage::Accept, true) == TitleStep::Publish);
    for source in [TitlePublication::Generated, TitlePublication::Fallback] {
        assert_eq!(title_completion(source, false), AgentTitleOutcome::Skipped);
    }
    assert_eq!(
        title_completion(TitlePublication::Generated, true),
        AgentTitleOutcome::Generated
    );
    assert_eq!(
        title_completion(TitlePublication::Fallback, true),
        AgentTitleOutcome::Fallback
    );
}

#[test]
fn queued_cancellation_boundaries() {
    use axum::{body::Body, extract::Request, http::Method};
    use cma_conversation_service::queued_cancellation::{
        agent_component, agent_id, cancellation_step, local_retry, operation_path, path_agent,
        CancellationStep,
    };

    assert!(agent_component(b"0-A_z9"));
    assert!(agent_component(&[b'_'; 256]));
    assert!(!agent_component(&[b'z'; 257]));
    assert!(!agent_component(b""));
    for octet in 0..=255u8 {
        assert_eq!(
            agent_component(&[octet]),
            octet.is_ascii_alphanumeric() || matches!(octet, b'-' | b'_')
        );
    }
    assert!(operation_path(
        "POST",
        "responses",
        "x",
        "queued-cancellation",
        None
    ));
    assert!(!operation_path(
        "POST",
        "responses",
        "",
        "queued-cancellation",
        None
    ));
    assert!(!operation_path(
        "POST",
        "responses",
        "x",
        "queued-cancellation",
        Some("")
    ));
    assert!(local_retry("p", "p"));
    assert!(!local_retry("p", "P"));
    assert_eq!(cancellation_step(false, false), CancellationStep::Final);
    assert_eq!(cancellation_step(false, true), CancellationStep::Final);
    assert_eq!(cancellation_step(true, false), CancellationStep::NoCapacity);
    assert_eq!(
        cancellation_step(true, true),
        CancellationStep::ResolveOwner
    );

    let good = "/api/v2/agents/agent_a-1/responses/id%2Ftail/queued-cancellation";
    let request = Request::post(good).body(Body::empty()).unwrap();
    assert_eq!(agent_id(&request).unwrap().0, "agent_a-1");
    assert_eq!(path_agent(good, &Method::POST), Some("agent_a-1"));
    assert_eq!(path_agent(good, &Method::GET), None);
    for bad in [
        "/api/v2/agents//responses/x/queued-cancellation",
        "/api/v2/agents/a.b/responses/x/queued-cancellation",
        "/api/v2/agents/a/responses//queued-cancellation",
        "/api/v2/agents/a/responses/x/queued-cancellation/",
        "/api/v2/agents/a/responses/x/queued-cancellation/y",
        "/api/v2/agents/a/response/x/queued-cancellation",
        "/api/v1/agents/a/responses/x/queued-cancellation",
    ] {
        assert!(path_agent(bad, &Method::POST).is_none(), "{bad}");
    }
}

#[test]
fn forward_boundaries() {
    use cma_conversation_service::forward::*;
    for field in [
        "x-cma-file-owner-handoff",
        "x-cma-file-write-not-entered",
        "x-cma-file-preview-identity",
    ] {
        assert!(!request_field(field));
    }
    for field in [
        "connection",
        "transfer-encoding",
        "keep-alive",
        "upgrade",
        "proxy-authenticate",
        "proxy-authorization",
        "trailer",
        "x-cma-file-owner-handoff",
        "x-cma-file-write-not-entered",
    ] {
        assert!(!response_field(field));
    }
    assert!(request_field("x-cma-file-preview-identity-extra"));
    assert!(response_field("x-cma-file-preview-identity"));
    assert!(response_field("set-cookie"));
    assert!(track_write(true, false, false));
    assert!(track_write(false, true, true));
    assert!(!track_write(false, true, false));
    assert!(!track_write(false, false, true));
    assert!(peer_refused(503, true));
    assert!(!peer_refused(503, false));
    assert!(!peer_refused(502, true));
    assert!(!peer_error(399));
    assert!(peer_error(400));
    assert!(peer_error(599));
    assert!(!peer_error(600));
    assert!(read_recovery(true, None, false));
    assert!(!read_recovery(false, None, true));
    assert!(read_recovery(false, Some(503), true));
    assert!(!read_recovery(false, Some(503), false));
    assert!(!read_recovery(false, Some(502), true));
}

#[test]
fn suggestion_generation_preserves_usage_and_order() {
    use cma_conversation_service::suggestion_generation::rules::{
        suggestion_elapsed, suggestion_rank, suggestion_result, SuggestionPlan, SuggestionReply,
    };

    assert!(
        suggestion_result(SuggestionReply::<u16, u64, u8>::Response {
            usage: 52,
            candidates: None,
        }) == SuggestionPlan::Invalid(52)
    );
    assert!(
        suggestion_result(SuggestionReply::<u16, u64, u8>::Response {
            usage: 11,
            candidates: Some(vec![]),
        }) == SuggestionPlan::Empty(11)
    );
    assert!(
        suggestion_result(SuggestionReply::<u16, u64, u8>::Response {
            usage: 27,
            candidates: Some(vec![4, 2, 8]),
        }) == SuggestionPlan::Ready {
            usage: 27,
            items: vec![4, 2, 8]
        }
    );
    assert!(
        suggestion_result(SuggestionReply::<u16, u64, u8>::Failure(2)) == SuggestionPlan::Failed(2)
    );
    assert!(
        suggestion_result(SuggestionReply::<u16, u64, u8>::Timeout) == SuggestionPlan::TimedOut
    );
    assert_eq!(suggestion_rank(0), 0);
    assert_eq!(suggestion_rank(2), 2);
    if let Some(wrapped) = (u32::MAX as usize).checked_add(1) {
        assert_eq!(suggestion_rank(wrapped), 0);
    }
    assert_eq!(suggestion_elapsed(123), 123);
    assert_eq!(suggestion_elapsed(u64::MAX as u128 + 1), 0);
}

#[test]
fn observation_admission_boundaries() {
    use axum::http::{HeaderMap, HeaderValue};
    use cma_conversation_service::observation_admission::*;
    assert_eq!(acknowledgement_header(), ("x-cma-read-admission", "1"));
    let mut headers = HeaderMap::new();
    assert!(!requested(&headers));
    headers.insert(HEADER, HeaderValue::from_static("1"));
    assert!(requested(&headers));
    headers.append(HEADER, HeaderValue::from_static("1"));
    assert!(!requested(&headers));
    assert!(!negotiated_read(1, Some("1 ")));
    assert!(negotiated_read(1, Some("1")));
    for field in [
        "x-cma-read-admission",
        "connection",
        "transfer-encoding",
        "keep-alive",
        "upgrade",
        "proxy-authenticate",
        "proxy-authorization",
        "trailer",
    ] {
        assert!(!visible_read_field(field));
    }
    assert!(visible_read_field("set-cookie"));
    assert!(head_limit(0));
    assert!(head_limit(65536));
    assert!(!head_limit(65537));
    assert!(!record_limit(0));
    assert!(record_limit(1));
    assert!(record_limit(65536));
    assert!(!record_limit(65537));
    assert!(!head_status(100));
    assert!(!head_status(199));
    assert!(head_status(200));
    assert!(head_status(503));
    assert_eq!(peer_head(503, 0, None), PeerHead::Legacy);
    assert_eq!(peer_head(200, 1, Some("1")), PeerHead::Decode);
    assert_eq!(peer_head(201, 1, Some("1")), PeerHead::Refuse);
    assert_eq!(peer_head(200, 2, Some("1")), PeerHead::Refuse);
    assert_eq!(peer_head(200, 1, Some("2")), PeerHead::Refuse);
    assert!(event_mime(200, Some("text/event-stream")));
    assert!(!event_mime(400, Some("text/event-stream")));
    assert!(!event_mime(200, Some("text/event-streamx")));
    assert!(observation_route(
        "",
        "api",
        "v1",
        "agui",
        Some("events"),
        None
    ));
    assert!(observation_route(
        "",
        "api",
        "v2",
        "responses",
        Some(""),
        Some("events")
    ));
    assert!(observation_route(
        "",
        "api",
        "v2",
        "agents",
        Some("a"),
        Some("responses")
    ));
    assert!(!observation_route(
        "",
        "api",
        "v2",
        "agents",
        Some("a"),
        Some("events")
    ));
    assert!(!observation_route(
        "",
        "api",
        "v2",
        "responses",
        Some("r"),
        Some("a/events")
    ));
    assert!(!observation_route(
        "",
        "api",
        "v2",
        "responses",
        Some(""),
        None
    ));
    assert_eq!(telemetry_contract("v1", "agui", "responses"), "agui");
    assert_eq!(telemetry_contract("v2", "agui", "responses"), "responses");
    assert_eq!(record_chunk(3, 4), 3);
    assert_eq!(record_chunk(10, 4), 4);
    assert_eq!(record_chunk(usize::MAX, usize::MAX), usize::MAX);
}

#[test]
fn relay_capacity_boundaries() {
    use axum::http::Method;
    use cma_conversation_service::relay_capacity::*;
    use tokio::sync::Semaphore;
    assert_eq!(
        class("/internal/agent-manager/v1/live/a/skills", &Method::POST),
        Class::Observer
    );
    assert_eq!(
        class("/internal/agent-manager/v1/control/a", &Method::GET),
        Class::Control
    );
    assert_eq!(
        class("/api/v1/agents/a/stop", &Method::POST),
        Class::Control
    );
    assert_eq!(
        class("/api/v1/agents//stop", &Method::POST),
        Class::Ordinary
    );
    assert_eq!(
        class(
            "/api/v2/agents/a/responses/r/queued-cancellation",
            &Method::POST
        ),
        Class::Control
    );
    assert_eq!(
        class(
            "/api/v2/agents/a/responses/r/queued-cancellation/",
            &Method::POST
        ),
        Class::Ordinary
    );
    assert_eq!(class("/a/recover-worktree", &Method::POST), Class::Control);
    assert_eq!(class("/a/skills", &Method::GET), Class::Ordinary);
    assert_eq!(
        class("/internal/agent-manager/v1/live", &Method::GET),
        Class::Ordinary
    );
    assert_eq!(class("skills", &Method::POST), Class::Ordinary);
    assert!(local_stop_route("POST", "a", "stop"));
    assert!(!local_stop_route("POST", "", "stop"));
    assert!(mixed_run("/api/v1/agui/run", &Method::POST));
    assert!(!mixed_run("/api/v1/agui/run/", &Method::POST));
    assert_eq!(
        body_budget(true, Class::Control),
        BodyBudget::Classification
    );
    assert_eq!(body_budget(false, Class::Control), BodyBudget::Control);
    assert_eq!(body_budget(false, Class::Observer), BodyBudget::Common);
    assert_eq!(ordinary_room(8, 5, 4, None), 1);
    assert_eq!(ordinary_room(8, 5, 4, Some(2)), 0);
    assert_eq!(ordinary_room(8, 5, 4, Some(6)), 3);
    assert!(queued_permit(Class::Control, false));
    assert!(!queued_permit(Class::Observer, false));
    assert!(!queued_permit(Class::Control, true));
    assert!(serialize_ordinary(Class::Ordinary));
    assert!(!serialize_ordinary(Class::Control));
    let ordinary = std::sync::Arc::new(Semaphore::new(2));
    let control = std::sync::Arc::new(Semaphore::new(3));
    let observer = std::sync::Arc::new(Semaphore::new(5));
    for (class, expected, permits) in [
        (Class::Ordinary, &ordinary, 2),
        (Class::Control, &control, 3),
        (Class::Observer, &observer, 5),
    ] {
        let selected = class_pool(class, &ordinary, &control, &observer);
        assert!(std::sync::Arc::ptr_eq(selected, expected));
        assert_eq!(selected.available_permits(), permits);
    }
    assert!(!admit_ordinary(Class::Ordinary, 0));
    assert!(admit_ordinary(Class::Ordinary, 1));
    assert!(admit_ordinary(Class::Control, 0));
    assert_eq!(slot_label(Class::Observer), "observer");
    assert_eq!(slot_label(Class::Control), "control");
    assert_eq!(slot_label(Class::Ordinary), "ordinary");
    assert_eq!(capacity_refusal(true, "obs", "ordinary"), "obs");
    assert_eq!(capacity_refusal(false, "obs", "ordinary"), "ordinary");
}

#[test]
fn observation_trace_boundaries() {
    use cma_conversation_service::observation_trace::*;
    for byte in 0u8..=255 {
        let expected = matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.');
        assert_eq!(trace_alias(&[byte]), expected);
    }
    assert!(!trace_alias(b""));
    assert!(trace_alias(&[b'x'; 128]));
    assert!(!trace_alias(&[b'x'; 129]));
    assert_eq!(
        trace_route("POST", "", "api", "v2", "responses", None, None),
        TracePath::Submit
    );
    assert_eq!(
        trace_route(
            "POST",
            "",
            "api",
            "v2",
            "agents",
            Some("a%2Fa"),
            Some("responses")
        ),
        TracePath::Submit
    );
    assert_eq!(
        trace_route(
            "GET",
            "",
            "api",
            "v2",
            "responses",
            Some("r"),
            Some("events")
        ),
        TracePath::Events
    );
    assert_eq!(
        trace_route(
            "GET",
            "",
            "api",
            "v2",
            "responses",
            Some(""),
            Some("events")
        ),
        TracePath::Ignore
    );
    assert_eq!(
        trace_route(
            "GET",
            "",
            "api",
            "v2",
            "responses",
            Some("r"),
            Some("events/")
        ),
        TracePath::Ignore
    );
    assert_eq!(
        trace_event(true, true, false, 503, None),
        TraceEvent::PeerUnavailable
    );
    assert_eq!(
        trace_event(true, true, true, 200, None),
        TraceEvent::Forwarded
    );
    assert_eq!(
        trace_event(false, true, true, 503, None),
        TraceEvent::Submitted
    );
    assert_eq!(
        trace_event(false, false, false, 200, Some("text/event-stream")),
        TraceEvent::Opened
    );
    assert_eq!(
        trace_event(false, false, true, 200, Some("text/event-stream")),
        TraceEvent::Silent
    );
    assert_eq!(
        trace_event(
            false,
            false,
            false,
            200,
            Some("text/event-stream; charset=utf-8")
        ),
        TraceEvent::Silent
    );
    assert_eq!(trace_hop(true), "receiving_peer");
    assert_eq!(trace_hop(false), "ingress");
    assert_eq!(trace_operation(true), "response_submit");
    assert_eq!(trace_operation(false), "response_events");
    assert_eq!(
        branch_label(Decision::ServiceMissing),
        "observation_service_missing"
    );
    assert_eq!(
        branch_label(Decision::AdmissionDecodeFailed),
        "admission_decode_failed"
    );
}

#[test]
fn relay_control_boundaries() {
    use cma_conversation_service::relay_control::*;
    assert!(ready_membership("/ready", false));
    assert!(!ready_membership("/ready", true));
    assert!(!ready_membership("/ready/", false));
    assert!(drain_path("/internal/agent-manager/v1/drain"));
    assert!(!drain_path("/internal/agent-manager/v1/drain/"));
    assert!(admit_drain_request("POST", true, 1));
    assert!(!admit_drain_request("POST", true, 0));
    assert!(!admit_drain_request("POST", true, 2));
    assert!(!admit_drain_request("POST", false, 1));
    assert!(!admit_drain_request("GET", true, 1));
    assert!(exact_drain_custody(
        "prestop",
        "manager-drain",
        "prestop",
        0,
        4,
        4
    ));
    assert!(!exact_drain_custody(
        "prestop",
        "manager-drain",
        "prestop",
        0,
        4,
        3
    ));
    assert!(!exact_drain_custody(
        "prestop",
        "manager-drain",
        "prestop",
        1,
        4,
        4
    ));
    assert!(!exact_drain_custody(
        "prestop",
        "manager-drain",
        "manager",
        0,
        4,
        4
    ));
    assert!(!exact_drain_custody(
        "operator",
        "manager-drain",
        "prestop",
        0,
        4,
        4
    ));
    assert_eq!(drain_scope(Some("captured"), "manager"), "captured");
    assert_eq!(drain_scope(None, "manager"), "manager");
    assert_eq!(drain_completion(true), 204);
    assert_eq!(drain_completion(false), 503);
    assert!(drain_client_status(204));
    assert!(!drain_client_status(200));
    assert!(!drain_client_status(503));
}

#[path = "boundary/service_skill.rs"]
mod service_skill;

#[test]
fn retained_upload_receipt_accepts_pending_or_exact() {
    use cma_conversation_service::media_continuations::upload_policy::{
        retained_upload_receipt_is_valid, AttachmentReceiptFields,
    };

    let id = "att_original".to_string();
    let agent = "agt_source".to_string();
    let name = "recording.wav".to_string();
    let path = "/home/attachments/agt_source/att_original/recording.wav".to_string();
    let media_type = "audio/wav".to_string();
    let digest = "abc".to_string();
    let other = "wrong".to_string();
    let receipt = AttachmentReceiptFields {
        id: &id,
        agent: &agent,
        name: &name,
        path: &path,
        size_bytes: 12,
        media_type: &media_type,
        digest: &digest,
    };
    assert!(retained_upload_receipt_is_valid(None));
    assert!(retained_upload_receipt_is_valid(Some((receipt, receipt))));
    for observed in [
        AttachmentReceiptFields { id: &other, ..receipt },
        AttachmentReceiptFields { agent: &other, ..receipt },
        AttachmentReceiptFields { name: &other, ..receipt },
        AttachmentReceiptFields { path: &other, ..receipt },
        AttachmentReceiptFields { media_type: &other, ..receipt },
        AttachmentReceiptFields { digest: &other, ..receipt },
        AttachmentReceiptFields { size_bytes: 13, ..receipt },
    ] {
        assert!(!retained_upload_receipt_is_valid(Some((receipt, observed))));
    }
}

#[test]
fn media_upload_authority_preserves_custody_and_resource_errors() {
    use cma_conversation_service::media_continuations::upload_policy::{
        media_upload_authority_failure, UploadAuthorityFailure, UploadAuthorityRoute,
    };

    assert_eq!(
        media_upload_authority_failure::<String>(UploadAuthorityFailure::CustodyUnavailable),
        UploadAuthorityRoute::Unavailable,
    );
    assert_eq!(
        media_upload_authority_failure::<String>(UploadAuthorityFailure::CustodyRefused),
        UploadAuthorityRoute::Forbidden,
    );
    assert_eq!(
        media_upload_authority_failure(UploadAuthorityFailure::Resource("exact failure".to_owned())),
        UploadAuthorityRoute::Resource("exact failure".to_owned()),
    );
}

#[test]
fn media_supplement_keeps_the_admission_failure_class() {
    use cma_conversation_service::media_continuations::upload_policy::{
        media_supplement_admission_failure, SupplementAdmissionFailure as Failure,
        SupplementAdmissionRoute as Route,
    };

    for (failure, expected) in [
        (Failure::LedgerUnavailable, Route::Unavailable),
        (Failure::LedgerCorrupt, Route::Unavailable),
        (Failure::LedgerQueueFull, Route::Unavailable),
        (Failure::AuthorityUnavailable, Route::Unavailable),
        (Failure::LedgerConflict, Route::Conflict),
        (Failure::LedgerIdempotencyConflict, Route::Conflict),
        (Failure::Input, Route::Invalid),
        (Failure::Refused, Route::Forbidden),
        (Failure::Resource("retained error"), Route::Resource("retained error")),
    ] {
        assert_eq!(media_supplement_admission_failure(failure), expected);
    }
}

#[test]
fn command_continuation_requires_the_original_proof_when_present() {
    use cma_conversation_service::media_continuations::continuation_policy::{
        continuation_proof_check, ContinuationProofCheck,
    };

    assert_eq!(continuation_proof_check::<String>(None), ContinuationProofCheck::Ordinary);
    let proof = "original receipt".to_owned();
    let ContinuationProofCheck::Validate(retained) = continuation_proof_check(Some(&proof)) else {
        panic!("a retained proof must be validated");
    };
    assert!(std::ptr::eq(retained, &proof));
}

#[test]
fn rendered_supplement_keeps_the_original_byte_order() {
    use cma_conversation_service::media_continuations::{
        artifact_policy::{render_supplement, SupplementRender},
        protocol::MediaContinuationKind,
    };

    for (kind, suffix, derived_text) in [
        (MediaContinuationKind::Original, "", ""),
        (MediaContinuationKind::Transcript, "\n\nTranscript:\n", "hello 你好"),
        (MediaContinuationKind::TextExcerpt, "\n\nText excerpt:\n", "one\ntwo"),
    ] {
        assert_eq!(
            render_supplement(SupplementRender {
                kind,
                name: "clip.wav",
                path: "/home/attachments/agt_a/clip.wav",
                media_type: "audio/wav",
                size: "512",
                source_digest: "original-digest",
                derived_text,
            }),
            format!(
                "{}{suffix}{derived_text}",
                concat!(
                    "Attachment available: clip.wav\n",
                    "Path: /home/attachments/agt_a/clip.wav\n",
                    "Media type: audio/wav\n",
                    "Size: 512 bytes\n",
                    "Source SHA-256: original-digest",
                ),
            ),
        );
    }
}

#[test]
fn media_continuation_kind_keeps_old_ordinals_and_tags() {
    use cma_conversation_service::media_continuations::protocol::{
        media_continuation_kind_from_ordinal, media_continuation_kind_wire, MediaContinuationKind,
    };
    use serde::de::value::{Error, U32Deserializer};
    use serde::Deserialize;

    for (ordinal, kind, tag) in [
        (0, MediaContinuationKind::Original, "original"),
        (1, MediaContinuationKind::Transcript, "transcript"),
        (2, MediaContinuationKind::TextExcerpt, "text_excerpt"),
    ] {
        assert_eq!(media_continuation_kind_wire(kind), (ordinal, tag));
        assert_eq!(media_continuation_kind_from_ordinal(ordinal), Some(kind));
        assert_eq!(
            MediaContinuationKind::deserialize(U32Deserializer::<Error>::new(ordinal)).unwrap(),
            kind,
        );
        assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{tag}\""));
        assert_eq!(serde_json::from_value::<MediaContinuationKind>(serde_json::json!(tag)).unwrap(), kind);
    }
    assert_eq!(media_continuation_kind_from_ordinal(3), None);
    assert!(MediaContinuationKind::deserialize(U32Deserializer::<Error>::new(3)).is_err());
    assert!(serde_json::from_str::<MediaContinuationKind>("\"Transcript\"").is_err());
}

#[test]
fn retained_activity_digest_keeps_the_original_canonical_bytes() {
    use cma_conversation_service::media_continuations::protocol::{activity_digest, sha256};

    for (raw, canonical) in [
        ("null", "null"),
        ("[-1,5,1.25,-0.0,true,false]", "[-1,5,1.25,-0.0,true,false]"),
        (
            r#"{"z":"hello\nthere","漢":["a",{"z":3,"a":4}],"a":[2,1]}"#,
            r#"{"a":[2,1],"z":"hello\nthere","漢":["a",{"a":4,"z":3}]}"#,
        ),
        (
            r#"{"z":18446744073709551615,"ab":-9223372036854775808,"é":"\\\"","a":{"x":{},"a":[]}}"#,
            r#"{"a":{"a":[],"x":{}},"ab":-9223372036854775808,"z":18446744073709551615,"é":"\\\""}"#,
        ),
    ] {
        let value: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(activity_digest(value), sha256(canonical.as_bytes()), "{raw}");
    }
}

#[test]
fn media_parent_requires_the_exact_current_binding_grant() {
    use cma_conversation_service::media_continuations::attestation_policy::exact_media_binding_grant;

    let proof = "proof".to_owned();
    let granted = exact_media_binding_grant("binding-7", Some(("binding-7", &proof))).unwrap();
    assert!(std::ptr::eq(granted, &proof));
    assert_eq!(
        exact_media_binding_grant("binding-7", Some(("binding-8", &proof))),
        None,
    );
    assert_eq!(exact_media_binding_grant::<String>("binding-7", None), None);
}

#[test]
fn command_custody_keeps_all_three_error_variants() {
    use cma_conversation_service::failure_policy::{
        authority_failure, custody_label, project_custody_failure, AuthorityFailure, AuthorityFailurePlan,
    };
    use cma_sandbox_domain::agent_access_records::CommandAuthorizationError;

    for (error, message, reason, route) in [
        (
            CommandAuthorizationError::Revoked,
            "the authority that admitted this command is no longer available",
            "custody_revoked",
            AuthorityFailurePlan::AuthorityRevoked,
        ),
        (
            CommandAuthorizationError::Unavailable,
            "current command authority could not be verified",
            "custody_unavailable",
            AuthorityFailurePlan::Retry,
        ),
        (
            CommandAuthorizationError::RenewalRequired,
            "refresh the sign-in before submitting a command",
            "custody_renewal_required",
            AuthorityFailurePlan::Retry,
        ),
    ] {
        assert_eq!(error.to_string(), message);
        let observed = project_custody_failure(&error);
        assert_eq!(custody_label(observed), reason);
        assert_eq!(authority_failure(AuthorityFailure::Custody(observed)), route);
    }
}

#[test]
fn command_refusal_keeps_all_exact_failure_codes() {
    use cma_conversation_service::failure_policy::{project_command_refusal, CommandRefusal};
    use cma_sandbox_domain::budget_error::BudgetError;
    use cma_sandbox_domain::command_failure_code::CommandFailureCode;

    for (refusal, expected) in [
        (CommandRefusal::SessionCapacity, CommandFailureCode::SessionCapacityUnavailable),
        (CommandRefusal::CredentialSetup, CommandFailureCode::CredentialSetupRequired),
        (CommandRefusal::Connections, CommandFailureCode::ConnectionsRequired),
        (CommandRefusal::AuthorityRevoked, CommandFailureCode::AuthorityRevoked),
        (CommandRefusal::AgentUnavailable, CommandFailureCode::AgentUnavailable),
        (CommandRefusal::TargetTurnChanged, CommandFailureCode::TargetTurnChanged),
        (CommandRefusal::ExecutionFailed, CommandFailureCode::ExecutionFailed),
        (CommandRefusal::Budget(BudgetError::OwnerExhausted), CommandFailureCode::OwnerBudgetExhausted),
        (CommandRefusal::Budget(BudgetError::TurnExhausted), CommandFailureCode::TurnBudgetExhausted),
        (CommandRefusal::Budget(BudgetError::PlatformExhausted), CommandFailureCode::PlatformBudgetExhausted),
        (CommandRefusal::Budget(BudgetError::InvalidPolicy), CommandFailureCode::BudgetUnavailable),
        (CommandRefusal::Budget(BudgetError::Unavailable), CommandFailureCode::BudgetUnavailable),
    ] {
        assert_eq!(project_command_refusal(refusal), expected);
    }
}

#[test]
fn media_attestation_uses_the_exact_provider_binding_suffix() {
    use cma_conversation_service::media_continuations::media_binding_suffix;

    for (authority, expected) in [
        ("binding:account-east", Some("account-east")),
        ("binding:", Some("")),
        ("binding:電源-🍵", Some("電源-🍵")),
        ("binding: binding:id ", Some(" binding:id ")),
        ("Binding:account-east", None),
        ("binding", None),
        (" binding:account-east", None),
        ("", None),
    ] {
        assert_eq!(media_binding_suffix(authority), expected);
    }
}

#[test]
fn preparation_failure_keeps_the_exact_rejection_and_retry_class() {
    use cma_conversation_domain::command_preparation_error::CommandPreparationError;
    use cma_conversation_service::failure_policy::{
        project_preparation_failure, PreparationFailure,
    };
    use cma_sandbox_domain::command_failure_code::CommandFailureCode;

    assert_eq!(
        project_preparation_failure(PreparationFailure::Rejected(CommandFailureCode::TargetTurnChanged)),
        CommandPreparationError::Rejected(CommandFailureCode::TargetTurnChanged),
    );
    assert_eq!(
        project_preparation_failure(PreparationFailure::StateChanged),
        CommandPreparationError::StateChanged,
    );
    assert_eq!(
        project_preparation_failure(PreparationFailure::AuthorityUnavailable),
        CommandPreparationError::AuthorityUnavailable,
    );
    assert_eq!(
        project_preparation_failure(PreparationFailure::DependencyUnavailable),
        CommandPreparationError::DependencyUnavailable,
    );
}

#[test]
fn command_lineage_keeps_wait_and_terminal_reason() {
    use cma_conversation_domain::command_readiness::CommandReadiness;
    use cma_conversation_service::failure_policy::command_lineage_result;
    use cma_sandbox_domain::command_failure_code::CommandFailureCode;
    use cma_sandbox_domain::readiness::LineageReadiness;

    for (observed, expected) in [
        (LineageReadiness::Eligible, Ok(())),
        (LineageReadiness::NeedsPreparation, Err(CommandReadiness::NeedsPreparation)),
        (LineageReadiness::WaitingForActiveTurn, Err(CommandReadiness::WaitingForActiveTurn)),
        (LineageReadiness::Unavailable, Err(CommandReadiness::Reject(CommandFailureCode::AgentUnavailable))),
        (LineageReadiness::TargetTurnChanged, Err(CommandReadiness::Reject(CommandFailureCode::TargetTurnChanged))),
    ] {
        assert_eq!(command_lineage_result(observed), expected);
    }
}

#[test]
fn reconciliation_pruning_keeps_recent_folds_and_backoff() {
    use cma_conversation_service::ReconcileSchedule;
    use layer2_core::ids::AgentCommandId;
    use std::time::Duration;
    use tokio::time::Instant;

    let now = Instant::now();
    let later = now + Duration::from_secs(1);
    let almost_expired = now + Duration::from_secs(299);
    let expiry = now + Duration::from_secs(300);
    let mut schedule = ReconcileSchedule::new(true);
    let oldest_fold = AgentCommandId("oldest-fold".into());
    schedule.succeeded(&oldest_fold, now);
    for index in 0..4095 {
        schedule.succeeded(&AgentCommandId(format!("retained-fold-{index}")), later);
    }
    let next = AgentCommandId("next-fold".into());

    schedule.prune(almost_expired);
    schedule.succeeded(&next, almost_expired);
    assert!(!schedule.current(&next, almost_expired, false));
    assert!(schedule.current(&oldest_fold, almost_expired, false));

    let older_failure = AgentCommandId("older-failure".into());
    let fresh_failure = AgentCommandId("fresh-failure".into());
    assert_eq!(schedule.failed(&older_failure, now), Duration::from_millis(250));
    assert_eq!(schedule.failed(&fresh_failure, later), Duration::from_millis(250));

    schedule.prune(expiry);
    schedule.succeeded(&next, expiry);
    assert!(schedule.current(&next, expiry, false));
    assert!(schedule.current(&AgentCommandId("retained-fold-0".into()), expiry, false));
    assert_eq!(schedule.failed(&older_failure, expiry), Duration::from_millis(250));
    assert_eq!(schedule.failed(&fresh_failure, expiry), Duration::from_millis(500));
}

#[test]
fn provider_tool_relay_admits_only_the_original_requests() {
    use cma_conversation_service::provider_tool_policy::{provider_tool_setup, provider_tool_target};

    assert!(provider_tool_target(false, false, false, false));
    assert!(!provider_tool_target(true, false, false, false));
    assert!(!provider_tool_target(false, true, false, false));
    assert!(!provider_tool_target(false, false, true, false));
    assert!(!provider_tool_target(false, false, false, true));
    for method in ["initialize", "ping", "tools/list", "notifications/initialized"] {
        assert_eq!(provider_tool_setup("2.0", method), Some(true));
    }
    assert_eq!(provider_tool_setup("2.0", "tools/call"), Some(false));
    assert_eq!(provider_tool_setup("1.0", "tools/call"), None);
    assert_eq!(provider_tool_setup("2.0", "tools/unknown"), None);
    assert_eq!(provider_tool_setup("2.0", " tools/call"), None);
}

#[test]
fn provider_tool_capability_borrows_the_exact_utf8_suffix() {
    use cma_conversation_service::provider_tool_policy::provider_tool_capability;

    let capability = "é".repeat(68);
    let bearer = format!("Bearer {capability}");
    let result = provider_tool_capability(&bearer).unwrap();
    assert_eq!(result, capability);
    assert!(std::ptr::eq(result, &bearer[7..]));

    for invalid in [
        format!("bearer {capability}"),
        format!("Bearer{}aa", "é".repeat(67)),
        format!("Bearer {}", "a".repeat(135)),
        format!("Bearer {}", "a".repeat(137)),
        format!("Bearer {}\u{a0}", "a".repeat(134)),
        format!("Bearer {} ", "a".repeat(135)),
    ] {
        assert_eq!(provider_tool_capability(&invalid), None);
    }
}

#[test]
fn provider_tool_response_keeps_the_original_head_and_size_limits() {
    use cma_conversation_service::provider_tool_policy::{
        provider_tool_response_chunk, provider_tool_response_head,
    };

    assert!(provider_tool_response_head(299, None));
    assert!(!provider_tool_response_head(300, None));
    assert!(!provider_tool_response_head(399, Some(b"identity")));
    assert!(provider_tool_response_head(400, Some(b"identity")));
    for encoding in [&b"Identity"[..], b"identity ", b"gzip", b""] {
        assert!(!provider_tool_response_head(200, Some(encoding)));
    }

    assert!(provider_tool_response_chunk(0, 4_194_304));
    assert!(provider_tool_response_chunk(4_194_303, 1));
    assert!(!provider_tool_response_chunk(4_194_304, 1));
    assert!(!provider_tool_response_chunk(0, 4_194_305));
    assert!(provider_tool_response_chunk(usize::MAX, 0));
}

#[test]
fn provider_tool_credential_checks_every_nonempty_byte_window() {
    use cma_conversation_service::provider_tool_policy::provider_tool_credential_bytes;

    assert!(provider_tool_credential_bytes(b"fixture", b"fixture"));
    assert!(provider_tool_credential_bytes(b"fixture-start", b"fixture"));
    assert!(provider_tool_credential_bytes(b"pre-fixture-end", b"fixture"));
    assert!(provider_tool_credential_bytes(b"ends-with-fixture", b"fixture"));
    assert!(provider_tool_credential_bytes("é-é".as_bytes(), "é-".as_bytes()));
    assert!(!provider_tool_credential_bytes(b"fixture", b"Fixture"));
    assert!(!provider_tool_credential_bytes(b"fix", b"fixture"));
    assert!(!provider_tool_credential_bytes(b"", b"fixture"));
    assert!(!provider_tool_credential_bytes(b"fixture", b""));
    assert!(!provider_tool_credential_bytes(b"", b""));
}

#[test]
fn provider_tool_media_type_uses_exact_ascii_case_folding() {
    use cma_conversation_service::provider_tool_policy::provider_tool_json_media;

    assert!(provider_tool_json_media(b"application/json"));
    assert!(provider_tool_json_media(b"APPLICATION/JSON"));
    assert!(provider_tool_json_media(b"Application/Json"));
    assert!(!provider_tool_json_media(b"application/json "));
    assert!(!provider_tool_json_media(b"application/json;v=2"));
    assert!(!provider_tool_json_media(b"application/xson"));
    assert!(!provider_tool_json_media(b"application/xml"));
    assert!(!provider_tool_json_media("applicatiön/json".as_bytes()));
}

#[test]
fn provider_tool_headers_refuse_duplicates_and_preserve_the_first() {
    use cma_conversation_service::provider_tool_policy::provider_tool_single_header;

    assert_eq!(provider_tool_single_header(None::<&str>, None::<&str>), Ok(None));
    assert_eq!(
        provider_tool_single_header(Some("original"), None::<&str>),
        Ok(Some("original"))
    );
    assert_eq!(provider_tool_single_header(Some("same"), Some("same")), Err(()));
    assert_eq!(provider_tool_single_header(Some("original"), Some("later")), Err(()));
}

#[test]
fn provider_tool_body_preserves_success_and_exact_refusal() {
    use cma_conversation_service::provider_tool_policy::{provider_tool_body, ProviderToolBodyRefusal};

    assert_eq!(provider_tool_body::<_, (), ()>(Ok(Ok(b"body"))), Ok(b"body"));
    assert_eq!(
        provider_tool_body::<&[u8], _, ()>(Ok(Err(13))),
        Err(ProviderToolBodyRefusal::TooLarge)
    );
    assert_eq!(
        provider_tool_body::<&[u8], (), _>(Err(5)),
        Err(ProviderToolBodyRefusal::TimedOut)
    );
}

#[test]
fn provider_tool_decoded_text_keeps_empty_and_exact_substrings() {
    use cma_conversation_service::provider_tool_policy::provider_tool_decoded_credential;

    for (text, credential, expected) in [
        ("", "", true),
        ("nonempty", "", true),
        ("", "nonempty", false),
        ("prefix-credential", "credential", true),
        ("prefix-credential", "Credential", false),
        ("é東京🙂", "東京", true),
        ("é東京🙂", "東京🙂x", false),
    ] {
        assert_eq!(
            provider_tool_decoded_credential(text.as_bytes(), credential.as_bytes()),
            expected
        );
        assert_eq!(text.contains(credential), expected);
    }
}

#[test]
fn provider_tool_response_decodes_every_nonempty_body() {
    use cma_conversation_service::provider_tool_policy::provider_tool_response_json;

    assert_eq!(provider_tool_response_json(b""), None);
    assert_eq!(provider_tool_response_json(b"{}"), Some(b"{}".as_slice()));
    assert_eq!(provider_tool_response_json(b"!"), Some(b"!".as_slice()));
    assert_eq!(provider_tool_response_json(b" "), Some(b" ".as_slice()));
}

#[path = "boundary/prepared_wake_policy.rs"]
mod prepared_wake_policy;

#[path = "boundary/runtime_update_wake_policy.rs"]
mod runtime_update_wake_policy;

#[path = "boundary/reconcile_wake_policy.rs"]
mod reconcile_wake_policy;

#[path = "boundary/poke_inbound_policy.rs"]
mod poke_inbound_policy;

#[path = "boundary/poke_outbound_policy.rs"]
mod poke_outbound_policy;

#[path = "boundary/file_identity.rs"]
mod file_identity;

#[path = "boundary/relay_diagnostic_policy.rs"]
mod relay_diagnostic_policy;

#[path = "boundary/relay_diagnostics.rs"]
mod relay_diagnostics;

#[path = "boundary/relay_public_access_policy.rs"]
mod relay_public_access_policy;

#[path = "boundary/relay_live_policy.rs"]
mod relay_live_policy;

#[path = "boundary/observation_route_policy.rs"]
mod observation_route_policy;

#[path = "boundary/observation_custody_policy.rs"]
mod observation_custody_policy;

#[path = "boundary/relay_maintenance_policy.rs"]
mod relay_maintenance_policy;

#[path = "boundary/sandbox_scheduler_rules.rs"]
mod sandbox_scheduler_rules;

#[path = "boundary/live_budget_stop_policy.rs"]
mod live_budget_stop_policy;

#[path = "boundary/agent_schedule_rules.rs"]
mod agent_schedule_rules;

#[path = "boundary/agent_log_fleet_policy.rs"]
mod agent_log_fleet_policy;

#[path = "boundary/cohort_preparation_rules.rs"]
mod cohort_preparation_rules;

#[path = "boundary/live_registry_rules.rs"]
mod live_registry_rules;

#[path = "boundary/output_receipt_rules.rs"]
mod output_receipt_rules;

#[path = "boundary/resource_effect_rules.rs"]
mod resource_effect_rules;
#[path = "boundary/effect_intent_identity.rs"]
mod effect_intent_identity;

#[path = "boundary/revocation_rules.rs"]
mod revocation_rules;

#[path = "boundary/resource_revocation_sweep.rs"]
mod resource_revocation_sweep;

#[path = "boundary/relay_auth_rules.rs"]
mod relay_auth_rules;

#[path = "boundary/relay_http_rules.rs"]
mod relay_http_rules;
#[path = "boundary/relay_http_admission.rs"]
mod relay_http_admission;

#[path = "boundary/relay_assembly_rules.rs"]
mod relay_assembly_rules;

#[path = "boundary/browser_control_rules.rs"]
mod browser_control_rules;
#[path = "boundary/browser_observation_rules.rs"]
mod browser_observation_rules;
#[path = "boundary/environment_rules.rs"]
mod environment_rules;

#[path = "boundary/file_rename_rules.rs"]
mod file_rename_rules;

#[path = "boundary/provider_tool_headers.rs"]
mod provider_tool_headers;


#[test]
fn provider_tool_decoded_fields_keep_empty_and_matching_text_distinct() {
    use cma_conversation_service::provider_tool_policy::provider_decoded_fields_reflect;
    assert!(provider_decoded_fields_reflect(&[b"clean", b"contains-marker-text"], b"marker"));
    assert!(provider_decoded_fields_reflect(&[b"contains-marker-text", b"clean"], b"marker"));
    assert!(!provider_decoded_fields_reflect(&[b"clean", b"different"], b"marker"));
    assert!(!provider_decoded_fields_reflect(&[], b""));
    assert!(provider_decoded_fields_reflect(&[b""], b""));
}

#[path = "boundary/outbound_wake_admission.rs"]
mod outbound_wake_admission;

#[path = "boundary/live_attachment_rules.rs"]
mod live_attachment_rules;
#[path = "boundary/external_event_read_policy.rs"]
mod external_event_read_policy;
#[path = "boundary/external_event_diagnostic_policy.rs"]
mod external_event_diagnostic_policy;

#[path = "boundary/replay_identity.rs"]
mod replay_identity;

#[path = "boundary/command_status_rules.rs"]
mod command_status_rules;

#[path = "boundary/observation_query_policy.rs"]
mod observation_query_policy;

#[path = "boundary/observation_read_headers.rs"]
mod observation_read_headers;

#[path = "boundary/queued_cancellation_read_rules.rs"]
mod queued_cancellation_read_rules;

#[path = "boundary/receipt_rules.rs"]
mod receipt_rules;
