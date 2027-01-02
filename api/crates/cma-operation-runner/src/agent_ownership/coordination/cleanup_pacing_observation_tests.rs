use super::*;

#[tokio::test]
async fn arbitrary_or_cancelled_confirmation_never_verifies_a_receiver() {
    let current = observation(1, "binding-a", false);
    assert!(!current.receiver_binding().unwrap().1);
    current.receiver_confirmed("binding-a");
    assert!(current.receiver_binding().unwrap().1);
    let a = observation(1, "binding-a", false);
    a.receiver_confirmed("different-binding");
    assert!(!a.receiver_binding().unwrap().1);
    a.revoke();
    a.receiver_confirmed("binding-a");
    assert!(!a.receiver_binding().unwrap().1);
    let bare = Authority::new(
        a.token.clone(),
        tokio::time::Instant::now() + Duration::from_secs(1),
    );
    assert_eq!(bare.receiver_binding(), None);
}

#[tokio::test(start_paused = true)]
async fn rotating_cancelled_batches_include_cooled_and_new_failures_fairly() {
    let (_, coordinator, first, _) = fixture(true).await;
    TransportAuthority::revoke(first.as_ref());
    let mut ids = vec![first.token.agent_id.clone()];
    for index in 1..8 {
        let a = coordinator
            .acquire(&AgentId(format!("cancelled-{index}")))
            .await
            .unwrap()
            .unwrap();
        a.register_receiver(Receiver::new("binding")).unwrap();
        TransportAuthority::revoke(a.as_ref());
        ids.push(a.token.agent_id.clone());
    }
    let mut visited = std::collections::BTreeSet::new();
    for _ in 0..2 {
        for authority in coordinator.cancelled_receivers().await {
            visited.insert(authority.token.agent_id.clone());
            assert!(coordinator.handoff_background(&authority).await.is_err());
        }
    }
    assert_eq!(visited.len(), ids.len());
    for id in ids {
        assert!(coordinator.background_cleanup_deferred(&id).await);
    }
}

#[tokio::test]
async fn an_unconfirmed_cleanup_is_reported_by_digest_and_names_only_a_sole_receiver() {
    use crate::agent_ownership::cleanup_pacing::CleanupAuthority;
    use std::sync::Mutex;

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

    let output = Output::default();
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(move || sink.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let owner = Authority::new(
        crate::agent_ownership::coordination::OwnershipToken {
            agent_id: AgentId("private-agent-marker".into()),
            instance_id: "private-instance-marker".into(),
            epoch: 7,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(15),
    );
    let report = |failures, delay| {
        output.0.lock().unwrap().clear();
        CleanupAuthority::report_unconfirmed_cleanup(owner.as_ref(), failures, delay);
        let text = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("private-"), "{text}");
        let events: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["level"], "WARN");
        events[0]["fields"].clone()
    };

    let none = report(3, Duration::from_millis(1500));
    assert_eq!(none["stage"], "cleanup_pacing");
    assert_eq!(none["reason"], "unconfirmed");
    assert_eq!(none["epoch"], 7);
    assert_eq!(none["failures"], 3);
    assert_eq!(none["retry_after_ms"], 1500);
    assert_eq!(none["intervention_required"], true);
    assert_eq!(none["agent_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(none["instance_sha256"].as_str().unwrap().len(), 64);
    assert!(none.get("receiver_sha256").is_none());

    owner
        .register_receiver(Receiver::new("private-receiver-a"))
        .unwrap();
    let sole = report(4, Duration::from_secs(2));
    assert_eq!(sole["receiver_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(sole["failures"], 4);
    assert_eq!(sole["retry_after_ms"], 2000);

    owner
        .register_receiver(Receiver::new("private-receiver-b"))
        .unwrap();
    assert!(report(5, Duration::from_secs(2))
        .get("receiver_sha256")
        .is_none());
}

#[tokio::test]
async fn an_unpublished_owner_starts_retired_and_admits_no_work() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let owner = Authority::unpublished(
        observation(1, "binding-a", false).token.clone(),
        store,
        crate::agent_ownership::coordination::MaintenancePolicy::Legacy,
    );
    assert!(owner.is_unpublished());
    assert!(owner.is_retiring());
    assert!(!owner.is_current());
    assert!(owner.cleanup.lock().await.local_quiescent);
    assert_eq!(owner.placement_target(), None);
    assert_eq!(owner.receiver_failure(), None);
    assert_eq!(owner.receiver_binding(), None);
    assert_eq!(
        owner.run(async {}).await,
        Err(crate::agent_ownership::coordination::OwnershipError::Stale)
    );
}
