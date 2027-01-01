//! Attachment handoff across managers and receipt replay.
use super::*;

#[tokio::test]
async fn previously_unseen_historical_restart_must_not_replace_current_restore() {
    let first = Fixture::new();
    let restart = first.restart(5, 5, &"d".repeat(64));
    first.submit(&restart).await;
    let (second, provider, runtime) = wire_fixture().await;
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    // This AM reconnects from durable identity before observing either mutation.
    let (live, socket) = attach(&second, &provider, &runtime, &batch, true).await;
    let live = live.unwrap();
    let key = (second.handle.clone(), second.agent.agent_id.clone());
    let original = second.transport.state.lock().await.links[&key].id;
    // The ledger returns the same inner receipt. This AM never issued the original Restart.
    second.submit(&restart).await;
    let (refused, _) = attach(&second, &provider, &runtime, &restart, false).await;
    assert!(
        refused.is_err(),
        "the receiver must reject the historical operation"
    );
    assert_eq!(second.transport.state.lock().await.links[&key].id, original);
    assert_eq!(
        second
            .transport
            .cached_attachment_receipt(&key.0, &key.1)
            .await
            .unwrap()
            .rt_op_id,
        batch.0.authority().1
    );
    drop((live, socket));
    assert!(
        second.select(&batch).await.is_ok(),
        "a first-seen retained acknowledgement must not displace the live Restore"
    );
}

#[tokio::test]
async fn unseen_historical_purge_must_leave_the_newer_restored_link_open() {
    let first = Fixture::new();
    let purge = first.purge(5, 5, &"c".repeat(64));
    first.submit(&purge).await;
    let second = Fixture::new();
    let batch = second.restore(7, 7, &"b".repeat(64), false);
    second.submit(&batch).await;
    let key = (second.handle.clone(), second.agent.agent_id.clone());
    let epochs = second.transport.open_epochs(&key).await;
    let (updates, _receive) = tokio::sync::mpsc::channel(4);
    let (bridge, _socket) =
        crate::hosted::live::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
    let authority = LinkAuthority {
        fence: 7,
        receipt_domain: Some(AttachmentDomain::Sandbox),
    };
    let _channel = second
        .transport
        .register_link_with_fence(key.clone(), epochs, bridge, None, Some(authority), None)
        .await
        .unwrap();
    let original = second.transport.state.lock().await.links[&key].id;
    second.submit(&purge).await;
    assert_eq!(
        second
            .transport
            .state
            .lock()
            .await
            .links
            .get(&key)
            .map(|link| link.id),
        Some(original),
        "first-seen historical Purge must leave the later Restore socket registered"
    );
}

#[tokio::test]
async fn durable_restart_from_another_manager_replaces_only_after_receiver_proof() {
    for historical_replay in [false, true] {
        let (first, provider, runtime) = wire_fixture().await;
        let second = Fixture::new();
        let a = first.restore(7, 7, &"a".repeat(64), false);
        let b = second.restart(5, 5, &"b".repeat(64));
        let (channel, socket) = attach(&first, &provider, &runtime, &a, true).await;
        let channel = channel.unwrap();
        let key = (first.handle.clone(), first.agent.agent_id.clone());
        let link = first.transport.state.lock().await.links[&key].id;
        let pin = first.transport.state.lock().await.attachment_receipts[&key]
            .stream
            .clone();
        second.submit(&b).await;
        assert!(
            first.select(&b).await.is_ok(),
            "an unseen durable Restart must reach the receiver"
        );
        let (refused, _) = attach(&first, &provider, &runtime, &b, false).await;
        assert!(refused.is_err());
        {
            let state = first.transport.state.lock().await;
            assert_eq!(state.links[&key].id, link);
            assert!(Arc::ptr_eq(&pin, &state.attachment_receipts[&key].stream));
            assert_eq!(
                state.attachment_receipts[&key].identity.rt_op_id,
                a.0.authority().1
            );
        }
        drop((channel, socket));
        tokio::time::timeout(Duration::from_secs(2), async {
            while first.transport.state.lock().await.links.contains_key(&key) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        if historical_replay {
            first.submit(&a).await;
            let old = first.select(&a).await.unwrap().unwrap();
            assert_eq!(
                old.stream_id,
                pin.get().copied(),
                "historical replay must retain the original stream pin"
            );
        }
        let mut identity = second.identity(&b);
        identity.stream_id = Some(uuid::Uuid::from_u128(2));
        let (success, socket) = attach_during(
            &first,
            &provider,
            &runtime,
            identity,
            true,
            std::future::ready(()),
        )
        .await;
        let channel = success.expect("receiver-confirmed durable Restart must register");
        let state = first.transport.state.lock().await;
        assert_eq!(
            state.attachment_receipts[&key].identity.rt_op_id,
            b.0.authority().1
        );
        assert_eq!(pin.get(), Some(&uuid::Uuid::from_u128(1)));
        assert_eq!(
            state.attachment_receipts[&key].stream.get(),
            Some(&uuid::Uuid::from_u128(2))
        );
        assert_ne!(state.links[&key].id, link);
        drop(state);
        first.transport.retire(&key.0).await.unwrap();
        drop((channel, socket));
    }
}

#[tokio::test]
async fn historical_receipt_seen_before_first_reconnect_cannot_claim_the_durable_successor() {
    let (f, provider, runtime) = wire_fixture().await;
    let old = f.restore(7, 7, &"a".repeat(64), false);
    let current = f.restart(5, 5, &"b".repeat(64));
    f.submit(&old).await;
    let (connected, socket) = attach(&f, &provider, &runtime, &current, true).await;
    let connected = connected
        .expect("receiver must choose the remote successor of a cached historical receipt");
    f.submit(&old).await;
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let state = f.transport.state.lock().await;
    assert_eq!(
        state.attachment_receipts[&key].identity.rt_op_id,
        current.0.authority().1
    );
    assert!(state.links[&key]
        .authority
        .unwrap()
        .receipt_domain
        .is_none());
    drop(state);
    assert!(f.transport.mutation_close_stamp(&key, 8).await.is_none());
    f.transport.retire(&key.0).await.unwrap();
    drop((connected, socket));
}

#[tokio::test]
async fn a_durable_only_ready_cannot_publish_across_a_concurrent_terminal_receipt() {
    let (f, provider, runtime) = wire_fixture().await;
    let old = f.restore(7, 7, &"a".repeat(64), false);
    let current = f.restart(5, 5, &"b".repeat(64));
    let (connected, socket) = attach(&f, &provider, &runtime, &old, true).await;
    let connected = connected.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let original = f.transport.state.lock().await.links[&key].id;
    let purge = f.purge(6, 6, &"c".repeat(64));
    let (late, other_socket) = attach_during(
        &f,
        &provider,
        &runtime,
        f.identity(&current),
        true,
        f.submit(&purge),
    )
    .await;
    assert!(late.is_err());
    let state = f.transport.state.lock().await;
    assert_eq!(state.links[&key].id, original);
    assert_eq!(
        state.attachment_receipts[&key].identity.rt_op_id,
        old.0.authority().1
    );
    drop(state);
    f.transport.retire(&f.handle).await.unwrap();
    drop((connected, socket, other_socket));
}
