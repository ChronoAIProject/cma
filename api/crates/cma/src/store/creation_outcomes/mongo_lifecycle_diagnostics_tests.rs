use std::sync::{Arc, Mutex};

use layer1_public::rest::creation_outcomes::Backend;
use sha2::{Digest, Sha256};
use tracing::instrument::WithSubscriber as _;

use super::{
    fixture, identity,
    mongo_lifecycle_route_tests::{lifecycle_query, routes, submit},
    Outcome, RefusalCode, SubjectId,
};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn refusal_and_recovery_logs_correlate_with_original_operations() {
    let (store, reader, today) = fixture().await;
    let owner = SubjectId::new("owner");
    let (app, operations, _slots) = routes(&store).await;
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_writer(move || writer.clone())
            .finish(),
    );
    // With a single registered dispatch, tracing can cache a callsite's
    // interest from a parallel test's thread, where this subscriber is absent.
    // Keep a second dispatch registered so callsite registration considers both.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());

    for (nonce, recovering, message) in [
        ('1', false, "Sandbox lifecycle creation refusal committed"),
        ('2', true, "Recovered terminal Sandbox creation evidence"),
    ] {
        let request = lifecycle_query(&store, &owner, today, &nonce.to_string().repeat(32));
        let receipt = submit(&app, &request).await;
        let id = receipt["id"].as_str().unwrap();
        let operation = operations.claim(id).await.unwrap().unwrap();
        let lease = operation.lease().unwrap();
        let fence = operation.creation_fence.unwrap();
        log.0.lock().unwrap().clear();

        async {
            if recovering {
                operations.fail(&lease, "fixture failure").await.unwrap();
                store.settle_failed_linked(&mut None).await.unwrap();
                store.settle_failed_linked(&mut None).await.unwrap();
            } else {
                for expected in [true, false] {
                    assert_eq!(
                        operations
                            .fail_fenced_creation(
                                &owner,
                                &lease,
                                &fence,
                                "fixture failure",
                                None,
                                RefusalCode::CreationFailed,
                            )
                            .await
                            .unwrap(),
                        expected,
                    );
                }
            }
        }
        .with_subscriber(subscriber.clone())
        .await;

        let bytes = log.0.lock().unwrap().clone();
        let captured = String::from_utf8(bytes).unwrap();
        assert!(!captured.contains(id));
        let events: Vec<_> = captured
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|row| row["fields"]["message"] == message)
            .collect();
        assert_eq!(events.len(), 1, "expected {message}: {captured}");
        let fields = &events[0]["fields"];
        assert_eq!(
            fields["operation_id_sha256"],
            format!("{:x}", Sha256::digest(id.as_bytes()))
        );
        assert_eq!(fields["creation_proof"], fence.record_id);
        assert!(matches!(
            reader.lookup(&identity(&store, &owner, &request), &request).await.unwrap(),
            Outcome::Refused { code: RefusalCode::CreationFailed, operation_id: Some(operation_id), .. }
            if operation_id == id
        ));
        assert_eq!(submit(&app, &request).await, receipt);
    }
    store.database.drop().await.unwrap();
}
