use super::*;
use crate::agent_ownership::coordination::{OwnershipToken, PROTOCOL_VERSION};
use cma_types::AgentId;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct MissingReceiver {
    cleanup_calls: AtomicUsize,
}

#[async_trait::async_trait]
impl ReceiverRevocation for MissingReceiver {
    fn identity(&self) -> String {
        "same-runtime-instance".into()
    }

    async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
        Err(AdapterError::Unavailable("fixture has no ACK".into()))
    }

    async fn settle(&self) -> cma_sandbox_adapter::Result<ReceiverCleanup> {
        self.cleanup_calls.fetch_add(1, Ordering::SeqCst);
        Ok(ReceiverCleanup::NoReceiver)
    }
}

fn authority() -> Arc<Authority> {
    Authority::new(
        OwnershipToken {
            protocol: PROTOCOL_VERSION,
            agent_id: AgentId("fixture-agent".into()),
            instance_id: "fixture-manager".into(),
            epoch: 1,
        },
        tokio::time::Instant::now() + Duration::from_secs(5),
    )
}

#[tokio::test]
async fn a_full_receiver_registry_keeps_existing_registration_custody() {
    struct Receiver {
        identity: String,
        revoked: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ReceiverRevocation for Receiver {
        fn identity(&self) -> String {
            self.identity.clone()
        }

        async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
            self.revoked.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let authority = authority();
    let receiver = |index| {
        Arc::new(Receiver {
            identity: format!("receiver-{index}"),
            revoked: AtomicUsize::new(0),
        })
    };
    let unsettled = receiver(0);
    let confirmed = receiver(1);
    authority.register_receiver(unsettled.clone()).unwrap();
    authority.register_receiver(confirmed.clone()).unwrap();
    authority
        .begin_receiver_confirmation(&confirmed.identity())
        .unwrap();
    for index in 2..64 {
        authority.register_receiver(receiver(index)).unwrap();
    }
    assert!(matches!(
        authority.register_receiver(receiver(64)),
        Err(AdapterError::Rejected(detail))
            if detail == "Agent Manager transport ownership is stale or unavailable"
    ));
    let replace_unsent = receiver(0);
    let replace_confirmed = receiver(1);
    authority.register_receiver(replace_unsent.clone()).unwrap();
    authority
        .register_receiver(replace_confirmed.clone())
        .unwrap();
    assert_eq!(authority.receivers.lock().unwrap().len(), 64);

    authority.revoke_transports().await.unwrap();
    assert_eq!(unsettled.revoked.load(Ordering::SeqCst), 0);
    assert_eq!(replace_unsent.revoked.load(Ordering::SeqCst), 1);
    assert_eq!(confirmed.revoked.load(Ordering::SeqCst), 1);
    assert_eq!(replace_confirmed.revoked.load(Ordering::SeqCst), 0);
    assert!(authority.receivers.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_stale_owner_changes_neither_receiver_registry() {
    let authority = authority();
    let original = Arc::new(MissingReceiver::default());
    let identity = original.identity();
    let original: Arc<dyn ReceiverRevocation> = original;
    authority.register_receiver(original.clone()).unwrap();
    authority.begin_receiver_confirmation(&identity).unwrap();
    authority.receiver_confirmed(&identity);
    assert!(authority
        .confirmed_receivers
        .lock()
        .unwrap()
        .contains(&identity));

    authority.revoke();
    let late: Arc<dyn ReceiverRevocation> = Arc::new(MissingReceiver::default());
    assert!(authority.register_receiver(late).is_err());
    let receivers = authority.receivers.lock().unwrap();
    assert_eq!(receivers.len(), 1);
    assert!(Arc::ptr_eq(&receivers[&identity].revocation, &original));
    assert!(authority
        .confirmed_receivers
        .lock()
        .unwrap()
        .contains(&identity));
}

struct Named(usize);

#[async_trait::async_trait]
impl ReceiverRevocation for Named {
    fn identity(&self) -> String {
        format!("receiver-{}", self.0)
    }

    async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn the_first_ended_receiver_in_identity_order_is_reported() {
    let authority = authority();
    for index in [3, 1, 2] {
        authority.register_receiver(Arc::new(Named(index))).unwrap();
    }
    let end = |identity: &str, failure| {
        let receivers = authority.receivers.lock().unwrap();
        receivers[identity].settlement_watch.record(failure);
    };
    assert_eq!(authority.receiver_settlement_failure(), None);
    end("receiver-3", ReceiverSettlementFailure::AuthorityLost);
    assert_eq!(
        authority.receiver_settlement_failure(),
        Some((
            "receiver-3".into(),
            ReceiverSettlementFailure::AuthorityLost
        ))
    );
    end("receiver-2", ReceiverSettlementFailure::Invalid);
    assert_eq!(
        authority.receiver_settlement_failure(),
        Some(("receiver-2".into(), ReceiverSettlementFailure::Invalid))
    );
}

#[tokio::test]
async fn a_repeat_at_capacity_clears_only_its_own_confirmation() {
    let authority = authority();
    for index in 0..64 {
        authority.register_receiver(Arc::new(Named(index))).unwrap();
    }
    for index in [3, 4] {
        let identity = format!("receiver-{index}");
        authority.begin_receiver_confirmation(&identity).unwrap();
        authority.receiver_confirmed(&identity);
    }
    let first = authority.receivers.lock().unwrap()["receiver-3"]
        .revocation
        .clone();
    authority.register_receiver(Arc::new(Named(3))).unwrap();
    let receivers = authority.receivers.lock().unwrap();
    assert_eq!(receivers.len(), 64);
    assert!(Arc::ptr_eq(&receivers["receiver-3"].revocation, &first));
    let confirmed = authority.confirmed_receivers.lock().unwrap();
    assert!(!confirmed.contains("receiver-3"));
    assert!(confirmed.contains("receiver-4"));
}

#[tokio::test]
async fn re_registration_preserves_possible_confirmation_and_observed_receiver() {
    for expected in [
        ReceiverConfirmationCustody::PossiblyDelivered,
        ReceiverConfirmationCustody::ReceiverObserved,
    ] {
        let authority = authority();
        let original = Arc::new(MissingReceiver::default());
        let replacement = Arc::new(MissingReceiver::default());
        authority.register_receiver(original.clone()).unwrap();
        let identity = original.identity();
        if expected == ReceiverConfirmationCustody::PossiblyDelivered {
            authority.begin_receiver_confirmation(&identity).unwrap();
        }
        authority.receiver_observed(&identity);
        authority.register_receiver(replacement.clone()).unwrap();
        assert!(authority
            .revoke_transports_after_local_drain()
            .await
            .is_err());
        assert_eq!(
            authority.receivers.lock().unwrap()[&identity].confirmation,
            expected
        );
        assert_eq!(original.cleanup_calls.load(Ordering::SeqCst), 1);
        assert_eq!(replacement.cleanup_calls.load(Ordering::SeqCst), 0);
        assert!(authority.begin_receiver_confirmation(&identity).is_err());
    }
}

#[tokio::test]
async fn receiver_handshake_only_confirms_a_current_registered_identity() {
    let authority = authority();
    let receiver = Arc::new(MissingReceiver::default());
    let identity = receiver.identity();
    const UNKNOWN: &str = "unknown-runtime-instance";
    authority.register_receiver(receiver.clone()).unwrap();

    authority.receiver_observed(UNKNOWN);
    assert!(matches!(
        authority.begin_receiver_confirmation(UNKNOWN),
        Err(AdapterError::Rejected(detail))
            if detail == "Agent Manager transport ownership is stale or unavailable"
    ));
    authority.receiver_confirmed(UNKNOWN);
    assert_eq!(authority.receivers.lock().unwrap().len(), 1);
    assert!(authority.confirmed_receivers.lock().unwrap().is_empty());

    authority.receiver_observed(&identity);
    assert_eq!(
        authority.receivers.lock().unwrap()[&identity].confirmation,
        ReceiverConfirmationCustody::ReceiverObserved
    );
    authority.begin_receiver_confirmation(&identity).unwrap();
    authority.receiver_observed(&identity);
    assert_eq!(
        authority.receivers.lock().unwrap()[&identity].confirmation,
        ReceiverConfirmationCustody::PossiblyDelivered
    );
    authority.receiver_confirmed(&identity);
    assert!(authority
        .confirmed_receivers
        .lock()
        .unwrap()
        .contains(&identity));

    // Re-registration clears the acknowledgement but preserves the revoker's custody.
    authority.register_receiver(receiver).unwrap();
    authority.revoke();
    assert!(matches!(
        authority.begin_receiver_confirmation(&identity),
        Err(AdapterError::Rejected(detail))
            if detail == "Agent Manager transport ownership is stale or unavailable"
    ));
    authority.receiver_confirmed(&identity);
    assert!(authority.confirmed_receivers.lock().unwrap().is_empty());

    let closed_authority = self::authority();
    closed_authority
        .register_receiver(Arc::new(MissingReceiver::default()))
        .unwrap();
    closed_authority.revoke();
    closed_authority.receiver_observed(&identity);
    assert_eq!(
        closed_authority.receivers.lock().unwrap()[&identity].confirmation,
        ReceiverConfirmationCustody::ReceiverObserved
    );
}

/// A receiver whose runtime has stopped. Only a pause lookup can show that.
#[derive(Default)]
struct StoppedReceiver {
    live_calls: AtomicUsize,
}

#[async_trait::async_trait]
impl ReceiverRevocation for StoppedReceiver {
    fn identity(&self) -> String {
        "stopped-runtime-instance".into()
    }

    async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        Err(AdapterError::Unavailable("fixture has stopped".into()))
    }

    async fn settle_stopped_receiver(
        &self,
        _pauses: &dyn ReceiverPauseLookup,
    ) -> Result<Option<ReceiverCleanup>, ReceiverSettlementFailure> {
        Ok(Some(ReceiverCleanup::StoppedAfterPause))
    }
}

struct Pauses;

#[async_trait::async_trait]
impl ReceiverPauseLookup for Pauses {
    async fn committed_pause_generation(
        &self,
        _sandbox_id: &str,
        _runtime: &cma_sandbox_adapter::RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure> {
        Ok(None)
    }

    async fn committed_receiver_replacement(
        &self,
        _sandbox_id: &str,
        _runtime: &cma_sandbox_adapter::RuntimeHandle,
        _predecessor_generation: u64,
    ) -> Result<
        Option<cma_sandbox_adapter::owner_protocol::ReceiverReplacement>,
        ReceiverSettlementFailure,
    > {
        Ok(None)
    }
}

#[tokio::test]
async fn a_stopped_receiver_settles_only_through_a_pause_lookup() {
    use crate::agent_ownership::coordination::MaintenancePolicy::{ContainFailures, Legacy};
    async fn settle(
        authority: &Authority,
        shutdown: bool,
        pauses: Option<&dyn ReceiverPauseLookup>,
    ) -> Result<(), OwnershipError> {
        if shutdown {
            authority.settle_transports_for_shutdown(pauses).await
        } else {
            authority.revoke_transports_with_pauses(pauses).await
        }
    }
    for (policy, shutdown) in [
        (Legacy, false),
        (Legacy, true),
        (ContainFailures, false),
        (ContainFailures, true),
    ] {
        let mut authority = authority();
        Arc::get_mut(&mut authority).unwrap().policy = policy;
        let receiver = Arc::new(StoppedReceiver::default());
        authority.register_receiver(receiver.clone()).unwrap();

        assert!(settle(&authority, shutdown, None).await.is_err());
        assert_eq!(receiver.live_calls.load(Ordering::SeqCst), 1);
        assert_eq!(authority.receivers.lock().unwrap().len(), 1);

        settle(&authority, shutdown, Some(&Pauses)).await.unwrap();
        assert_eq!(receiver.live_calls.load(Ordering::SeqCst), 1);
        assert!(authority.receivers.lock().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn the_transport_wait_ends_with_the_authority() {
    let authority = authority();
    let wait = Duration::from_millis(1);
    let ended = TransportAuthority::revoked(authority.as_ref());
    assert!(tokio::time::timeout(wait, ended).await.is_err());
    authority.revoke();
    let ended = TransportAuthority::revoked(authority.as_ref());
    assert!(tokio::time::timeout(wait, ended).await.is_ok());
}

#[tokio::test]
async fn a_negative_receiver_proof_requires_the_local_drain_path() {
    for (policy, early_settle_calls) in [
        (crate::agent_ownership::coordination::MaintenancePolicy::Legacy, 0),
        (
            crate::agent_ownership::coordination::MaintenancePolicy::ContainFailures,
            1,
        ),
    ] {
        let mut authority = authority();
        Arc::get_mut(&mut authority).unwrap().policy = policy;
        let receiver = Arc::new(MissingReceiver::default());
        let identity = receiver.identity();
        authority.register_receiver(receiver.clone()).unwrap();

        assert!(authority.revoke_transports().await.is_err());
        assert_eq!(
            receiver.cleanup_calls.load(Ordering::SeqCst),
            early_settle_calls
        );
        assert!(authority.begin_receiver_confirmation(&identity).is_err());

        authority
            .revoke_transports_after_local_drain()
            .await
            .unwrap();
        assert_eq!(
            authority.receivers.lock().unwrap()[&identity].confirmation,
            ReceiverConfirmationCustody::NeverSent
        );
        assert_eq!(
            receiver.cleanup_calls.load(Ordering::SeqCst),
            early_settle_calls + 1
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_join_timeout_never_settles_a_receiver() {
    let authority = authority();
    let receiver = Arc::new(MissingReceiver::default());
    authority.register_receiver(receiver.clone()).unwrap();
    let pending = authority.admit_work().unwrap();

    assert!(tokio::time::timeout(
        Duration::from_secs(1),
        authority.revoke_transports_after_local_drain(),
    )
    .await
    .is_err());
    assert_eq!(receiver.cleanup_calls.load(Ordering::SeqCst), 0);
    assert!(authority.admit_work().is_err());

    drop(pending);
    authority
        .revoke_transports_after_local_drain()
        .await
        .unwrap();
    assert_eq!(
        authority.receivers.lock().unwrap()[&receiver.identity()].confirmation,
        ReceiverConfirmationCustody::NeverSent
    );
    assert_eq!(receiver.cleanup_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn settle_transports_revokes_remaining_healthy_receivers_after_earlier_failure() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct ToggleReceiver {
        id: &'static str,
        acknowledge: AtomicBool,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ReceiverRevocation for ToggleReceiver {
        fn identity(&self) -> String {
            self.id.into()
        }

        async fn revoke(&self) -> cma_sandbox_adapter::Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.acknowledge.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err(AdapterError::Unavailable("synthetic receiver error".into()))
            }
        }
    }

    for after_local_drain in [false, true] {
        let authority = authority();
        let dead_first = Arc::new(ToggleReceiver {
            id: "a-dead-pre-pause",
            acknowledge: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        let healthy_middle = Arc::new(ToggleReceiver {
            id: "b-healthy-post-resume",
            acknowledge: AtomicBool::new(true),
            calls: AtomicUsize::new(0),
        });
        let dead_last = Arc::new(ToggleReceiver {
            id: "c-dead-tail",
            acknowledge: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        });
        for receiver in [&dead_first, &healthy_middle, &dead_last] {
            authority.register_receiver(receiver.clone()).unwrap();
            authority
                .begin_receiver_confirmation(&receiver.identity())
                .unwrap();
            authority.receiver_confirmed(&receiver.identity());
        }

        let first = if after_local_drain {
            authority.revoke_transports_after_local_drain().await
        } else {
            authority.revoke_transports().await
        };
        assert!(matches!(first, Err(OwnershipError::Unavailable(_))));
        assert_eq!(dead_first.calls.load(Ordering::SeqCst), 1);
        assert_eq!(healthy_middle.calls.load(Ordering::SeqCst), 1);
        assert_eq!(dead_last.calls.load(Ordering::SeqCst), 1);
        {
            let remaining = authority.receivers.lock().unwrap();
            assert!(!remaining.contains_key("b-healthy-post-resume"));
            assert!(remaining.contains_key("a-dead-pre-pause"));
            assert!(remaining.contains_key("c-dead-tail"));
            let confirmed = authority.confirmed_receivers.lock().unwrap();
            assert!(!confirmed.contains("b-healthy-post-resume"));
            assert!(confirmed.contains("a-dead-pre-pause"));
            assert!(confirmed.contains("c-dead-tail"));
        }

        dead_first.acknowledge.store(true, Ordering::Release);
        dead_last.acknowledge.store(true, Ordering::Release);
        let second = if after_local_drain {
            authority.revoke_transports_after_local_drain().await
        } else {
            authority.revoke_transports().await
        };
        assert!(second.is_ok());
        assert_eq!(dead_first.calls.load(Ordering::SeqCst), 2);
        assert_eq!(healthy_middle.calls.load(Ordering::SeqCst), 1);
        assert_eq!(dead_last.calls.load(Ordering::SeqCst), 2);
        assert!(authority.receivers.lock().unwrap().is_empty());
        assert!(authority.confirmed_receivers.lock().unwrap().is_empty());
    }
}
