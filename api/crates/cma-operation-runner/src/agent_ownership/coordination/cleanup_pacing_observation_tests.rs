use super::*;

#[tokio::test]
async fn arbitrary_or_cancelled_confirmation_never_verifies_a_receiver() {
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
