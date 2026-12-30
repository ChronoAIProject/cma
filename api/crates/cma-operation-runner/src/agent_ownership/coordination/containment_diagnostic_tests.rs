use super::containment_test_support::{manager, Receiver, Store};
use super::*;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn typed_cleanup_failure_keeps_its_class_and_hashed_receiver_lineage() {
    use cma_sandbox_adapter::owner_protocol::{
        ReceiverCleanup, ReceiverRevocation, ReceiverSettlementFailure as Failure,
        ReceiverSettlementWatch, TransportAuthority,
    };
    use sha2::{Digest, Sha256};

    struct ClassifiedReceiver(Failure);
    #[async_trait::async_trait]
    impl ReceiverRevocation for ClassifiedReceiver {
        fn identity(&self) -> String {
            "raw-receiver-sentinel".into()
        }
        fn sandbox_id(&self) -> Option<&str> {
            Some("raw-sandbox-sentinel")
        }
        async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
            panic!("containment must use typed settlement")
        }
        async fn settle_typed(
            &self,
            _: &ReceiverSettlementWatch,
        ) -> Result<ReceiverCleanup, Failure> {
            Err(self.0)
        }
    }

    // Keep tracing from caching a concurrent unobserved thread's first event
    // as disabled for this thread-local subscriber.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    for (failure, reason) in [
        (Failure::Unavailable, "transport_unavailable"),
        (Failure::Invalid, "authority_lost"),
    ] {
        let store = Arc::new(Store::default());
        let manager = manager(store.clone(), false, 2).await;
        let owner = manager
            .acquire(&AgentId("raw-agent-sentinel".into()))
            .await
            .unwrap()
            .unwrap();
        owner
            .register_receiver(Arc::new(ClassifiedReceiver(failure)))
            .unwrap();
        let output = Output::default();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_writer(output.clone())
            .finish();
        let _subscriber = tracing::subscriber::set_default(subscriber);
        let parent = tracing::info_span!("caller", identity = "raw-parent-sentinel");
        let _entered = parent.enter();
        let error = owner
            .revoke_transports_after_local_drain()
            .await
            .unwrap_err();
        assert_eq!(
            matches!(error, OwnershipError::Invalid(_)),
            failure == Failure::Invalid
        );
        assert_eq!(owner.receivers.lock().unwrap().len(), 1);
        assert_eq!(
            store
                .release_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        let event: serde_json::Value = serde_json::from_str(captured.trim()).unwrap();
        let fields = &event["fields"];
        assert_eq!(fields["reason"], reason);
        assert_eq!(fields["stage"], "receiver_revocation");
        assert_eq!(fields["after_local_drain"], true);
        for (key, raw) in [
            ("agent_sha256", owner.token.agent_id.as_str()),
            ("instance_sha256", owner.token.instance_id.as_str()),
            ("receiver_sha256", "raw-receiver-sentinel"),
            ("sandbox_sha256", "raw-sandbox-sentinel"),
        ] {
            assert_eq!(fields[key], format!("{:x}", Sha256::digest(raw.as_bytes())));
            assert!(!captured.contains(raw), "{captured}");
        }
        assert!(!captured.contains("raw-parent-sentinel"), "{captured}");
    }
}

#[tokio::test(start_paused = true)]
async fn containment_events_distinguish_proofs_and_exclude_raw_identity_error_and_parent_fields() {
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let store = Arc::new(Store::default());
    let manager = manager(store.clone(), false, 2).await;
    let old = manager
        .acquire(&AgentId("raw-agent-sentinel".into()))
        .await
        .unwrap()
        .unwrap();
    Receiver::install(&old, "private-receiver-sentinel", true);
    let releasable = manager
        .acquire(&AgentId("raw-second-sentinel".into()))
        .await
        .unwrap()
        .unwrap();
    let receiver = Receiver::install(&releasable, "another-receiver-sentinel", true);
    let correlation = releasable.receiver_correlation();
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(output.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let parent = tracing::info_span!("untrusted_parent", actor = "private-parent-sentinel");
    let _parent = parent.enter();
    assert_eq!(manager.retirement_background(&old).await.unwrap(), None);
    store.inner.release(&old.token).await.unwrap();
    let next = store
        .inner
        .acquire(&old.token.agent_id, &manager.instance_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        manager.retirement_background(&old).await.unwrap(),
        Some(Settlement::Superseded {
            newer_epoch: next.token.epoch
        })
    );
    assert_eq!(
        manager.retirement_background(&releasable).await.unwrap(),
        None
    );
    receiver
        .fail
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        manager.retirement_background(&releasable).await.unwrap(),
        Some(Settlement::Released)
    );
    store.inner.partition(true);
    assert!(matches!(
        manager.maintain_step().await.unwrap(),
        MaintenanceStep::RetryAt(_)
    ));
    store.inner.partition(false);
    tokio::time::advance(Duration::from_millis(250)).await;
    assert!(matches!(
        manager.maintain_step().await.unwrap(),
        MaintenanceStep::Confirmed { .. }
    ));
    let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    for outcome in [
        "pending",
        "superseded",
        "released",
        "retry_started",
        "recovered",
    ] {
        assert!(
            captured.contains(&format!("outcome=\"{outcome}\"")),
            "{captured}"
        );
    }
    for private in [
        "raw-agent-sentinel",
        "raw-second-sentinel",
        "private-receiver-sentinel",
        "another-receiver-sentinel",
        "private-parent-sentinel",
        "synthetic receiver unavailable",
        "synthetic store partition",
        "instance_id",
        "agent_id",
    ] {
        assert!(!captured.contains(private), "{captured}");
    }
    let superseded = captured
        .lines()
        .find(|line| line.contains("outcome=\"superseded\""))
        .unwrap();
    assert!(superseded.contains("receiver_housekeeping"));
    assert!(!superseded.contains("released") && !superseded.contains("ACK"));

    let mut matching = captured
        .lines()
        .filter(|line| line.contains(&correlation.agent_sha256));
    let failure = matching
        .find(|line| line.contains("Receiver revocation could not be confirmed"))
        .unwrap();
    let acknowledgement = matching
        .find(|line| line.contains("Receiver revocation acknowledged"))
        .unwrap();
    let release = matching
        .find(|line| line.contains("Ownership cleanup completed"))
        .unwrap();
    for line in [failure, acknowledgement, release] {
        assert!(line.contains(&correlation.instance_sha256), "{line}");
        assert!(
            line.contains(&format!("epoch={}", releasable.token.epoch)),
            "{line}"
        );
    }
    for line in [failure, acknowledgement] {
        assert!(
            line.contains(correlation.receiver_sha256.as_deref().unwrap()),
            "{line}"
        );
    }
    assert!(release.contains("outcome=\"released\""));
    assert_eq!(
        captured.matches("Receiver revocation acknowledged").count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn first_retirement_source_survives_late_failures_and_repeated_cleanup() {
    use cma_sandbox_adapter::owner_protocol::{
        OwnershipPhase, ReceiverRevocationSource, TransportAuthority,
    };

    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let store = Arc::new(Store::default());
    let manager = manager(store.clone(), false, 2).await;
    let id = AgentId("private-retirement-agent".into());
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(output.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let mut last_epoch = 0;
    for expected in [
        "inactive",
        "cooperative",
        "receiver_confirm_failed",
        "confirmation_dropped",
        "renewal_store_unavailable",
    ] {
        let owner = manager.acquire(&id).await.unwrap().unwrap();
        assert!(owner.token.epoch > last_epoch);
        last_epoch = owner.token.epoch;
        Receiver::install(&owner, "private-receiver", false);
        match expected {
            "inactive" => owner.begin_retirement(RetirementIntent::Inactive).unwrap(),
            "cooperative" => owner
                .begin_retirement(RetirementIntent::Cooperative)
                .unwrap(),
            "confirmation_dropped" => {
                owner.revoke_from(ReceiverRevocationSource::ConfirmationDropped)
            }
            "receiver_confirm_failed" => {
                owner
                    .record_failure_and_revoke(OwnershipFailure::http(OwnershipPhase::Confirm, 409))
                    .await
            }
            _ => {
                // Rejected before dispatch, so release need not wait for an uncertain write.
                *store.renewal.lock().unwrap() = Some(Ok(None));
                manager.maintain().await.unwrap();
            }
        }
        assert!(!owner.is_current());
        owner
            .record_failure_and_revoke(OwnershipFailure::http(OwnershipPhase::Challenge, 403))
            .await;
        owner.revoke();
        for _ in 0..2 {
            assert_eq!(
                manager.retirement_background(&owner).await.unwrap(),
                Some(Settlement::Released)
            );
        }
        let captured = String::from_utf8(std::mem::take(&mut *output.0.lock().unwrap())).unwrap();
        assert!(!captured.contains("private-"));
        let mut lines = captured
            .lines()
            .filter(|line| line.contains("Ownership cleanup completed"));
        let event: serde_json::Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert_eq!(event["fields"]["epoch"], owner.token.epoch);
        assert_eq!(event["fields"]["first_retirement_source"], expected);
        assert_eq!(captured.matches("first_retirement_source").count(), 1);
        assert!(lines.next().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn first_retirement_source_records_drain_once_even_after_a_late_failure() {
    use cma_sandbox_adapter::owner_protocol::{OwnershipPhase, TransportAuthority};
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let manager = manager(Arc::new(Store::default()), false, 1).await;
    let owner = manager
        .acquire(&AgentId("private-drain-agent".into()))
        .await
        .unwrap()
        .unwrap();
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(output.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    manager.stop_admission();
    owner
        .record_failure_and_revoke(OwnershipFailure::http(OwnershipPhase::Confirm, 409))
        .await;
    for _ in 0..2 {
        let until = tokio::time::Instant::now() + Duration::from_secs(2);
        assert_eq!(
            manager.drain_authority_until(&owner, until).await.unwrap(),
            Settlement::Released
        );
    }
    let captured = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    assert_eq!(
        captured
            .matches("first_retirement_source=\"manager_drain\"")
            .count(),
        1
    );
    assert!(!captured.contains("private-drain-agent"));
}
