use super::*;
use crate::{
    ingress::{routing_plan::fixture, routing_store::test_server::Server},
    telemetry::provider_start::Measurement,
};
use serde_json::json;
use std::sync::atomic::Ordering;

fn candidate(alternate: bool, source: &[u8]) -> Candidate {
    let request = fixture::request(
        |value| {
            value["routing"]["default_targets"] = if alternate {
                json!(["default"])
            } else {
                json!(["default", fixture::NYX])
            }
        },
        fixture::message("confirmed admission"),
    );
    Candidate::prepare(
        &request,
        &fixture::routed(&request),
        source,
        &fixture::keys(),
        fixture::NOW,
    )
    .unwrap()
}

#[tokio::test]
async fn confirmed_fresh_root_reuses_validated_snapshot_but_replay_checks_storage() {
    let server = Server::start().await;
    let upload = candidate(false, &vec![b'x'; 70 * 1024]);
    let measurement = Measurement::new(4).unwrap();
    let store = server.store().with_start_measurement(measurement.clone());
    let plan = store.admit(&upload).await.unwrap();
    assert_eq!(&plan, upload.prepared_plan());
    {
        let reads = server.memory.interaction_reads.lock().unwrap();
        assert_eq!(reads.get(upload.admission_id()), Some(&1));
        for index in 0..upload.manifest.chunk_hashes.len() {
            assert!(!reads.contains_key(&upload.manifest.chunk_id(index)));
        }
    }
    let sample = measurement.snapshot().samples.remove(0);
    assert!(sample.commit_lower_ns.is_some());
    assert!(sample.admission_confirmed_ns.is_some());
    assert_eq!(store.load(upload.identity()).await.unwrap(), Some(plan));
    let chunk = upload.manifest.chunk_id(0);
    server
        .memory
        .rows
        .lock()
        .unwrap()
        .get_mut(&chunk)
        .unwrap()
        .blob[20] ^= 1;
    let writes = server.memory.writes.load(Ordering::SeqCst);
    assert!(matches!(
        store.load(upload.identity()).await,
        Err(AdmissionError::Corrupt)
    ));
    assert!(matches!(
        store.admit(&upload).await,
        Err(AdmissionError::Corrupt)
    ));
    assert_eq!(server.memory.writes.load(Ordering::SeqCst), writes);
}

#[tokio::test]
async fn uncertain_chunk_or_root_still_requires_confirmed_storage_evidence() {
    for root in [false, true] {
        for (stored, lose_read) in [(false, false), (true, false), (true, true)] {
            let server = Server::start().await;
            let upload = candidate(false, &vec![b'x'; 70 * 1024]);
            let id = if root {
                upload.admission_id().to_owned()
            } else {
                upload.manifest.chunk_id(0)
            };
            server.fault(id.clone(), stored, lose_read);
            let measurement = Measurement::new(4).unwrap();
            let store = server.store().with_start_measurement(measurement.clone());
            let result = store.admit(&upload).await;
            if stored && !lose_read {
                assert_eq!(result.unwrap(), *upload.prepared_plan());
                let sample = measurement.snapshot().samples.remove(0);
                assert_eq!(sample.commit_lower_ns.is_some(), !root);
                assert_eq!(sample.admission_confirmed_ns.is_some(), !root);
            } else {
                assert_eq!(result, Err(AdmissionError::Uncertain));
                assert!(!measurement.snapshot().samples.remove(0).admitted);
            }
            let reads = server.memory.interaction_reads.lock().unwrap()[&id];
            assert!(reads >= if root { 2 } else { 1 });
            assert_eq!(store.admit(&upload).await.unwrap(), *upload.prepared_plan());
        }
    }
}

#[tokio::test]
async fn competing_routing_snapshot_returns_the_winning_original_after_conflict() {
    let server = Server::start().await;
    let original = candidate(false, b"same logical source");
    let winner = server.store().admit(&original).await.unwrap();
    let contender = candidate(true, b"same logical source");
    assert_eq!(original.request_hash(), contender.request_hash());
    assert_ne!(original.prepared_plan(), contender.prepared_plan());
    *server.memory.hidden_reads.lock().unwrap() = Some((original.admission_id().into(), 2));
    let measurement = Measurement::new(4).unwrap();
    let restored = server
        .store()
        .with_start_measurement(measurement.clone())
        .admit(&contender)
        .await
        .unwrap();
    assert_eq!(restored, winner);
    assert_eq!(
        server.memory.rows.lock().unwrap()[original.admission_id()].version,
        1
    );
    let sample = measurement.snapshot().samples.remove(0);
    assert!(sample.commit_lower_ns.is_none());
    assert!(sample.admission_confirmed_ns.is_none());
}

#[tokio::test]
async fn duplicate_with_consumed_ticket_cannot_commit_a_new_reservation() {
    for hidden in [false, true] {
        for unavailable in [false, true] {
            let server = Server::start().await;
            let mut request = fixture::request(fixture::targets, fixture::message("media"));
            if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
                &mut request.activity.kind
            {
                attachments.push(
                    serde_json::from_value(
                        json!({"reference":"media", "kind":"file", "filename":"notes.txt"}),
                    )
                    .unwrap(),
                );
            }
            let digest = cmaeg_core::seal::event_ref::activity_digest(&request.activity);
            fixture::rewrite_ref(&mut request, |event| event.activity_sha256 = Some(digest));
            let upload = Candidate::prepare(
                &request,
                &fixture::routed(&request),
                b"media",
                &fixture::keys(),
                fixture::NOW,
            )
            .unwrap();
            let fence = Arc::new(crate::turns::routed::observability_fence::StartFence::new(
                std::time::Duration::from_secs(5),
            ));
            let mut store = server.store();
            store.start_fence = Some(fence.clone());
            let winner = store.admit(&upload).await.unwrap();
            for target in &winner.targets {
                assert!(fence.take(&winner.identity, &target.id).is_some());
            }
            if hidden {
                *server.memory.hidden_reads.lock().unwrap() =
                    Some((upload.admission_id().into(), 1));
            }
            if unavailable {
                server.fault(upload.admission_id().into(), false, false);
            }
            assert_eq!(store.admit(&upload).await.unwrap(), winner);
            for target in &winner.targets {
                assert!(fence.take(&winner.identity, &target.id).is_none());
            }
        }
    }
}

#[tokio::test]
async fn admission_after_replay_miss_still_restores_the_racing_winner() {
    let server = Server::start().await;
    let original = candidate(false, b"same source");
    let store = server.store();
    let winner = store.admit(&original).await.unwrap();
    let contender = candidate(true, b"same source");
    assert_eq!(store.admit_after_miss(&contender).await.unwrap(), winner);
    assert_eq!(
        store
            .admit_after_miss(&candidate(true, b"changed source"))
            .await,
        Err(AdmissionError::Conflict)
    );
}
