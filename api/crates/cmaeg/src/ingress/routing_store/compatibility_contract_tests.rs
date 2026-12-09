use super::{AdmissionError, Candidate};
use crate::ingress::routing_plan::fixture;

#[test]
fn direct_custom_retries_ignore_receipt_time_but_preserve_producer_content() {
    let original = fixture::custom(None);
    let prepare = |activity: cmaeg_core::activity::Activity| {
        let request = fixture::request(fixture::targets, activity);
        Candidate::prepare_compatibility(
            &request,
            &Candidate::direct_activity_source(&request.activity),
            &fixture::keys(),
            fixture::NOW,
        )
        .unwrap()
    };
    let first = prepare(original.clone());
    let mut retry = original.clone();
    retry.occurred_at = "2026-10-27T01:02:03Z".into();
    let retry = prepare(retry);
    assert_eq!(first.admission_id(), retry.admission_id());
    assert_eq!(first.request_hash(), retry.request_hash());
    for change_time in [false, true] {
        let mut changed = original.clone();
        let cmaeg_core::activity::ActivityKind::Event { ce, .. } = &mut changed.kind else {
            unreachable!()
        };
        if change_time {
            ce.time = Some("2026-10-27T01:02:03Z".into());
        } else {
            ce.data = Some(serde_json::json!({"changed": true}));
        }
        let changed = prepare(changed);
        assert_eq!(first.admission_id(), changed.admission_id());
        assert_ne!(first.request_hash(), changed.request_hash());
    }
}

#[test]
fn direct_target_admission_rejects_an_activity_changed_after_its_reference_was_sealed() {
    let mut request = fixture::request(fixture::targets, fixture::message("original"));
    assert!(
        Candidate::prepare_compatibility(&request, b"source", &fixture::keys(), fixture::NOW)
            .is_ok()
    );
    let cmaeg_core::activity::ActivityKind::Message { text, .. } = &mut request.activity.kind
    else {
        unreachable!()
    };
    text.push_str(" (edited)");
    assert!(matches!(
        Candidate::prepare_compatibility(&request, b"source", &fixture::keys(), fixture::NOW),
        Err(AdmissionError::Invalid)
    ));
}

#[test]
fn duplicate_direct_target_requests_keep_one_admission_identity() {
    let first = fixture::request(fixture::targets, fixture::message("original"));
    let duplicate = fixture::request(fixture::targets, fixture::message("original"));
    let prepare = |request: &_| {
        Candidate::prepare_compatibility(request, b"source", &fixture::keys(), fixture::NOW)
            .unwrap()
    };
    let first = prepare(&first);
    let duplicate = prepare(&duplicate);
    assert_eq!(first.admission_id(), duplicate.admission_id());
    assert_eq!(first.request_hash(), duplicate.request_hash());
}

#[tokio::test]
async fn transport_compatibility_still_requires_replica_or_profile_authority() {
    let request = fixture::request(fixture::targets, fixture::message("original"));
    let candidate =
        Candidate::prepare_compatibility(&request, b"source", &fixture::keys(), fixture::NOW)
            .unwrap();
    let store = super::PlanStore::new(
        crate::records::RecordClient::new("http://127.0.0.1:9", "synthetic-service").unwrap(),
        std::sync::Arc::new(fixture::keys()),
    );
    assert!(matches!(
        store.replay_compatibility(&request, b"source", false).await,
        Err(AdmissionError::Invalid)
    ));
    assert!(matches!(
        store.admit_compatibility(&candidate, &request).await,
        Err(AdmissionError::Invalid)
    ));
}

#[test]
fn explicit_default_consumer_keeps_the_canonical_default_event_reference() {
    let mut request = fixture::request(fixture::targets, fixture::message("original"));
    let original =
        Candidate::prepare_compatibility(&request, b"source", &fixture::keys(), fixture::NOW)
            .unwrap();
    request.consumer = Some(cmaeg_core::ids::ConsumerId::default_consumer());
    let explicit =
        Candidate::prepare_compatibility(&request, b"source", &fixture::keys(), fixture::NOW)
            .unwrap();
    assert_eq!(original.admission_id(), explicit.admission_id());
    assert_eq!(original.request_hash(), explicit.request_hash());
}
