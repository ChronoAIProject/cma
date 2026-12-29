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
