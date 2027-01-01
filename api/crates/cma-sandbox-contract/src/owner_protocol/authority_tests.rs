use super::*;
use crate::owner_protocol::OwnershipFailureReason;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct PauseLookup {
    paused: Option<u64>,
    replacement_reads: AtomicUsize,
}

#[async_trait::async_trait]
impl ReceiverPauseLookup for PauseLookup {
    async fn committed_pause_generation(
        &self,
        _: &str,
        _: &RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure> {
        Ok(self.paused)
    }

    async fn committed_receiver_replacement(
        &self,
        _: &str,
        _: &RuntimeHandle,
        _: u64,
    ) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure> {
        self.replacement_reads.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }
}

#[tokio::test]
async fn default_pause_lookup_keeps_original_priority() {
    let runtime = RuntimeHandle::new("fixture-runtime");
    let lookup = PauseLookup {
        paused: Some(7),
        replacement_reads: AtomicUsize::new(0),
    };
    let exact = lookup
        .committed_receiver_stop("fixture", &runtime, 7)
        .await
        .unwrap();
    assert_eq!(exact.paused_generation, Some(7));
    assert_eq!(lookup.replacement_reads.load(Ordering::Relaxed), 0);
    for generation in [0, 8] {
        let result = lookup
            .committed_receiver_stop("fixture", &runtime, generation)
            .await
            .unwrap();
        assert!(result.paused_generation.is_none());
    }
    assert_eq!(lookup.replacement_reads.load(Ordering::Relaxed), 2);
}

struct FixtureOwner {
    owner: TransportOwner,
    live: AtomicBool,
}

#[async_trait::async_trait]
impl TransportAuthority for FixtureOwner {
    fn owner(&self) -> TransportOwner {
        self.owner.clone()
    }
    fn is_current(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }
    fn register_receiver(&self, _: Arc<dyn ReceiverRevocation>) -> crate::Result<()> {
        Ok(())
    }
    fn begin_receiver_confirmation(&self, _: &str) -> crate::Result<()> {
        Ok(())
    }
    async fn check(&self) -> crate::Result<()> {
        Ok(())
    }
    async fn renew_for_challenge(&self) -> crate::Result<()> {
        Ok(())
    }
    async fn record_failure(&self, _: OwnershipFailure) {
        assert!(self.is_current());
    }
    async fn revoked(&self) {}
    fn revoke(&self) {
        self.live.store(false, Ordering::Relaxed);
    }
}

struct FixtureReceiver(bool);

#[async_trait::async_trait]
impl ReceiverRevocation for FixtureReceiver {
    fn identity(&self) -> String {
        "fixture-receiver".into()
    }
    async fn revoke(&self) -> crate::Result<()> {
        if self.0 {
            Ok(())
        } else {
            Err(crate::AdapterError::AccessRevoked)
        }
    }
}

fn owner() -> TransportOwner {
    TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: "fixture-agent".into(),
        instance_id: "fixture-instance".into(),
        epoch: 7,
    }
}

#[tokio::test]
async fn default_settlement_and_scope_preserve_custody() {
    let authority = Arc::new(FixtureOwner {
        owner: owner(),
        live: AtomicBool::new(true),
    });
    let held: Arc<dyn TransportAuthority> = authority.clone();
    assert_eq!(current_header(), Ok(None));
    scope(held.clone(), async {
        assert!(Arc::ptr_eq(&held, &current_authority().unwrap()));
        let encoded = current_header().unwrap().unwrap();
        assert_eq!(
            TransportOwner::from_header(&encoded).unwrap(),
            authority.owner
        );
        authority
            .record_failure_and_revoke(OwnershipFailure::new(
                OwnershipPhase::Renew,
                OwnershipFailureReason::Deadline,
            ))
            .await;
        assert_eq!(current_header(), Err(crate::AdapterError::AccessRevoked));
    })
    .await;
    assert!(current_authority().is_none());
    let watch = ReceiverSettlementWatch::default();
    assert_eq!(
        FixtureReceiver(true).settle_typed(&watch).await,
        Ok(ReceiverCleanup::Acknowledged)
    );
    assert_eq!(watch.terminal(), None);
    assert_eq!(
        FixtureReceiver(false).settle_typed(&watch).await,
        Err(ReceiverSettlementFailure::Unclassified)
    );
    assert_eq!(
        watch.terminal(),
        Some(ReceiverSettlementFailure::Unclassified)
    );
}

#[tokio::test]
async fn inspection_scope_keeps_binding_expiry_and_refusal() {
    let runtime = RuntimeHandle::new("fixture-runtime");
    let expiry = SystemTime::now() + std::time::Duration::from_secs(60);
    let fixture = StagingInspectionRefusal::new(runtime.as_str().into(), expiry);
    assert!(!fixture.applies(&runtime, expiry));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = seen.clone();
    let receiver = super::super::capture_receiver(
        runtime.as_str(),
        "fixture-pod",
        Some("fixture-container"),
        Some(0),
    )
    .unwrap();
    let refusal = OwnershipFailure::new(OwnershipPhase::Confirm, OwnershipFailureReason::Deadline);
    let lost = OwnershipFailure::new(
        OwnershipPhase::Confirm,
        OwnershipFailureReason::AuthorityLost,
    );
    let result = observe_inspection_failure(
        move |event| recorded.lock().unwrap().push(event),
        Some(fixture),
        async {
            assert!(staging_inspection_refused(&runtime));
            assert!(!staging_inspection_refused(&RuntimeHandle::new("foreign")));
            record_inspection_refusal(owner(), receiver.clone(), lost);
            record_inspection_refusal(owner(), receiver, refusal);
            23
        },
    )
    .await;
    assert_eq!(result, 23);
    assert!(!staging_inspection_refused(&runtime));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].failure, refusal);
    assert_eq!(seen[0].owner, owner());
    assert_eq!(seen[0].receiver.runtime_id(), runtime.as_str());
}
