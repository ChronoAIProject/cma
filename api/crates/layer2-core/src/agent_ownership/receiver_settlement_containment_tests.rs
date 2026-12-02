use super::containment_test_support::{manager, Store};
use super::*;
use layer3_adapter::owner_protocol::{
    ReceiverCleanup, ReceiverConfirmationCustody, ReceiverSettlementFailure as Failure,
    ReceiverSettlementWatch,
};
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
use std::sync::{atomic::Ordering, Arc};

struct ClassifiedReceiver {
    failure: Failure,
    hold: bool,
    acknowledges: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl ReceiverRevocation for ClassifiedReceiver {
    fn identity(&self) -> String {
        "classified".into()
    }
    async fn revoke(&self) -> layer3_adapter::Result<()> {
        panic!("enabled retirement must use typed settlement")
    }
    async fn settle_typed(
        &self,
        _: ReceiverConfirmationCustody,
        outcome: &ReceiverSettlementWatch,
    ) -> Result<ReceiverCleanup, Failure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.acknowledges.load(Ordering::SeqCst) {
            return Ok(ReceiverCleanup::Acknowledged);
        }
        outcome.record(self.failure);
        self.entered.notify_one();
        if self.hold {
            std::future::pending::<()>().await;
        }
        Err(self.failure)
    }
}

fn classified(failure: Failure, hold: bool) -> Arc<ClassifiedReceiver> {
    Arc::new(ClassifiedReceiver {
        failure,
        hold,
        acknowledges: Default::default(),
        entered: tokio::sync::Notify::new(),
        calls: Default::default(),
    })
}

struct UnclassifiedReceiver;
#[async_trait::async_trait]
impl ReceiverRevocation for UnclassifiedReceiver {
    fn identity(&self) -> String {
        "unclassified".into()
    }
    async fn revoke(&self) -> layer3_adapter::Result<()> {
        Err(layer3_adapter::AdapterError::Rejected(
            "synthetic protocol refusal".into(),
        ))
    }
}

#[tokio::test(start_paused = true)]
async fn unclassified_receiver_refusal_is_quarantined_with_typed_failure() {
    let store = Arc::new(Store::default());
    let manager = manager(store.clone(), false, 2).await;
    let old = manager
        .acquire(&AgentId("old".into()))
        .await
        .unwrap()
        .unwrap();
    old.register_receiver(Arc::new(UnclassifiedReceiver))
        .unwrap();
    let result = manager.retirement_background(&old).await;
    assert!(
        matches!(result, Err(OwnershipError::Invalid(_))),
        "an unclassified receiver refusal must retain its typed diagnosis"
    );
    assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
    assert_eq!(old.receivers.lock().unwrap().len(), 1);
    assert_eq!(manager.owned().await.len(), 1);
    assert!(!old.is_current());
}

#[tokio::test(start_paused = true)]
async fn every_receiver_category_has_an_explicit_policy_and_retains_unsettled_custody() {
    for failure in [
        Failure::Deadline,
        Failure::Unavailable,
        Failure::IncompatibleProtocol,
        Failure::Invalid,
        Failure::AuthorityLost,
        Failure::Unclassified,
    ] {
        let store = Arc::new(Store::default());
        let manager = manager(store.clone(), false, 2).await;
        let old = manager
            .acquire(&AgentId("old".into()))
            .await
            .unwrap()
            .unwrap();
        let healthy = manager
            .acquire(&AgentId("healthy".into()))
            .await
            .unwrap()
            .unwrap();
        old.register_receiver(classified(failure, false)).unwrap();
        let result = manager.retirement_background(&old).await;
        match failure {
            Failure::Deadline | Failure::Unavailable => {
                assert_eq!(result.unwrap(), None);
                manager.maintain().await.unwrap();
                assert!(healthy.is_current());
                assert!(manager.is_ready());
            }
            Failure::IncompatibleProtocol => {
                assert_eq!(result, Err(OwnershipError::IncompatibleProtocol))
            }
            Failure::AuthorityLost => assert_eq!(result, Err(OwnershipError::Stale)),
            Failure::Invalid | Failure::Unclassified => {
                assert!(matches!(result, Err(OwnershipError::Invalid(_))))
            }
        }
        manager.maintain().await.unwrap();
        assert!(healthy.is_current() && manager.is_ready());
        assert!(!old.is_current());
        if !failure.is_transient() {
            assert_eq!(
                old.receiver_settlement_failure(),
                Some(("classified".into(), failure))
            );
            assert!(manager.acquire(&old.token.agent_id).await.is_err());
        }
        assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
        assert_eq!(old.receivers.lock().unwrap().len(), 1);
        assert_eq!(manager.owned().await.len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn known_terminal_result_wins_over_diagnostic_timeout_or_cancelled_attempt() {
    for cancel in [false, true] {
        let store = Arc::new(Store::default());
        let manager = manager(store.clone(), false, 1).await;
        let old = manager
            .acquire(&AgentId("old".into()))
            .await
            .unwrap()
            .unwrap();
        let receiver = classified(Failure::IncompatibleProtocol, true);
        old.register_receiver(receiver.clone()).unwrap();
        let task = tokio::spawn({
            let manager = manager.clone();
            let old = old.clone();
            async move { manager.retirement_background(&old).await }
        });
        receiver.entered.notified().await;
        if cancel {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        } else {
            assert_eq!(
                task.await.unwrap(),
                Err(OwnershipError::IncompatibleProtocol)
            );
        }
        assert_eq!(
            manager.retirement_background(&old).await,
            Err(OwnershipError::IncompatibleProtocol)
        );
        assert_eq!(receiver.calls.load(Ordering::SeqCst), 2);
        assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
        assert_eq!(old.receivers.lock().unwrap().len(), 1);
        assert_eq!(manager.owned().await.len(), 1);
        assert!(manager.maintain().await.is_ok());
        assert!(manager.is_ready());
    }
}

#[tokio::test(start_paused = true)]
async fn transient_exchange_timeout_keeps_partial_ack_without_forging_completion() {
    let store = Arc::new(Store::default());
    let manager = manager(store.clone(), false, 1).await;
    let old = manager
        .acquire(&AgentId("old".into()))
        .await
        .unwrap()
        .unwrap();
    let acked = super::containment_test_support::Receiver::install(&old, "a", false);
    old.register_receiver(classified(Failure::Unavailable, true))
        .unwrap();
    assert_eq!(manager.retirement_background(&old).await.unwrap(), None);
    assert_eq!(acked.calls.load(Ordering::SeqCst), 1);
    assert_eq!(old.receivers.lock().unwrap().len(), 1);
    assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
    assert!(old.settlement_error().is_none());
    assert!(manager.maintain().await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn quarantined_receiver_settles_only_after_ack_or_verified_successor() {
    for successor in [false, true] {
        let store = Arc::new(Store::default());
        let manager = manager(store.clone(), false, 2).await;
        let old = manager
            .acquire(&AgentId("old".into()))
            .await
            .unwrap()
            .unwrap();
        let healthy = manager
            .acquire(&AgentId("healthy".into()))
            .await
            .unwrap()
            .unwrap();
        let receiver = classified(Failure::AuthorityLost, false);
        old.register_receiver(receiver.clone()).unwrap();
        assert_eq!(
            manager.retirement_background(&old).await,
            Err(OwnershipError::Stale)
        );
        manager.maintain().await.unwrap();
        assert!(healthy.is_current() && manager.is_ready());
        assert!(old.run(async { 42 }).await.is_err());
        assert!(manager.acquire(&old.token.agent_id).await.is_err());
        assert_eq!(
            manager.handoff(&old, async { Ok(()) }).await,
            Err(OwnershipError::Stale)
        );
        *store.observation.lock().unwrap() = Some(None);
        assert_eq!(
            manager.retirement_background(&old).await,
            Err(OwnershipError::Stale)
        );
        assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
        if successor {
            store.inner.release(&old.token).await.unwrap();
            let next = store
                .inner
                .acquire(&old.token.agent_id, &manager.instance_id)
                .await
                .unwrap()
                .unwrap();
            let mut invalid = next.clone();
            invalid.token.protocol += 1;
            *store.observation.lock().unwrap() = Some(Some(invalid));
            assert!(manager.retirement_background(&old).await.is_err());
            assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
            *store.observation.lock().unwrap() = Some(Some(next.clone()));
            assert_eq!(
                manager.retirement_background(&old).await.unwrap(),
                Some(Settlement::Superseded {
                    newer_epoch: next.token.epoch
                })
            );
            assert_eq!(store.release_calls.load(Ordering::SeqCst), 0);
            assert_eq!(old.receivers.lock().unwrap().len(), 1);
            *store.observation.lock().unwrap() = None;
            let replacement = manager.acquire(&old.token.agent_id).await.unwrap().unwrap();
            assert_eq!(replacement.token, next.token);
            assert!(replacement.is_current());
            assert_eq!(
                manager.retirement_background(&old).await.unwrap(),
                Some(Settlement::Superseded {
                    newer_epoch: next.token.epoch
                })
            );
            assert!(Arc::ptr_eq(
                &replacement,
                &manager.local(&old.token.agent_id).await.unwrap()
            ));
        } else {
            receiver.acknowledges.store(true, Ordering::SeqCst);
            assert_eq!(
                manager.retirement_background(&old).await.unwrap(),
                Some(Settlement::Released)
            );
            assert_eq!(store.release_calls.load(Ordering::SeqCst), 1);
            assert!(old.receivers.lock().unwrap().is_empty());
        }
        assert!(healthy.is_current() && manager.is_ready());
    }
}
