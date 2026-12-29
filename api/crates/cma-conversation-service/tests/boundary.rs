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
fn command_fast_paths_keep_exact_authority_and_queue_window() {
    use cma_conversation_service::execution_policy::*;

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
        authorized_command_route(true, true, false),
        AuthorizedCommandRoute::ReturnRevival
    );
    assert_eq!(
        authorized_command_route(false, true, false),
        AuthorizedCommandRoute::RefuseMissingGuard
    );
    assert_eq!(
        authorized_command_route(false, true, true),
        AuthorizedCommandRoute::AttachSourceGuard
    );
    assert_eq!(
        authorized_command_route(false, false, false),
        AuthorizedCommandRoute::Execute
    );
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
