//! Socket registration, invalidation and concurrent opens.
use super::*;

#[tokio::test]
async fn restart_purges_its_own_opening_but_foreign_fault_cannot_cancel_ready() {
    for purge_same_agent in [false, true] {
        let (f, provider, runtime) = wire_fixture().await;
        let batch = f.restore(7, 7, &"b".repeat(64), false);
        let restart = f.restart(5, 5, &"d".repeat(64));
        f.submit(&batch).await;
        f.submit(&restart).await;
        let interruption = if purge_same_agent {
            f.purge(6, 6, &"e".repeat(64))
        } else {
            f.restore(8, 8, &"a".repeat(64), true)
        };
        let (result, socket) = attach_during(
            &f,
            &provider,
            &runtime,
            f.identity(&restart),
            true,
            f.submit(&interruption),
        )
        .await;
        let key = (f.handle.clone(), f.agent.agent_id.clone());
        let registered = f.transport.state.lock().await.links.contains_key(&key);
        if purge_same_agent {
            assert!(
                result.is_err(),
                "a same-domain purge must withdraw an opening Restart"
            );
            assert!(!registered);
        } else {
            // The receiver still proves this Restart. No local link was present when the historical fault arrived.
            assert!(
                result.is_ok(),
                "the current Agent receiver must determine its attachment"
            );
            assert!(registered);
        }
        f.transport.retire(&f.handle).await.unwrap();
        drop((result, socket));
    }
}

#[tokio::test]
async fn current_agent_purge_closes_the_confirmed_socket_and_rejects_replay() {
    let (f, provider, runtime) = wire_fixture().await;
    let batch = f.restore(7, 7, &"a".repeat(64), false);
    let restart = f.restart(5, 5, &"b".repeat(64));
    f.submit(&batch).await;
    f.submit(&restart).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &restart, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    assert!(f.transport.state.lock().await.links.contains_key(&key));
    f.submit(&f.purge(6, 6, &"e".repeat(64))).await;
    assert!(!f.transport.state.lock().await.links.contains_key(&key));
    f.submit(&restart).await;
    assert!(
        f.select(&restart).await.is_err(),
        "the Agent purge tombstone must fence the old Restart"
    );
    drop((channel, socket));
}

#[tokio::test]
async fn refused_same_domain_candidate_preserves_the_verified_receipt_and_link() {
    let (f, provider, runtime) = wire_fixture().await;
    let original = f.restart(5, 5, &"a".repeat(64));
    f.submit(&original).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &original, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let link = f.transport.state.lock().await.links[&key].id;
    let successor = f.restart(6, 6, &"b".repeat(64));
    f.submit(&successor).await;
    let (refused, _) = attach(&f, &provider, &runtime, &successor, false).await;
    assert!(refused.is_err());
    assert_eq!(
        f.transport
            .cached_attachment_receipt(&key.0, &key.1)
            .await
            .unwrap()
            .rt_op_id,
        original.0.authority().1,
        "a refused successor must preserve the proved same-domain receipt"
    );
    assert_eq!(f.transport.state.lock().await.links[&key].id, link);
    f.transport.retire(&f.handle).await.unwrap();
    drop((channel, socket));
}

#[tokio::test]
async fn stop_requires_the_agent_fence_domain_to_close_a_proved_link() {
    for known_agent in [false, true] {
        let (f, provider, runtime) = wire_fixture().await;
        let current = if known_agent {
            let restart = f.restart(5, 5, &"a".repeat(64));
            f.submit(&restart).await;
            restart
        } else {
            // A manager can reattach from durable Restore identity alone.
            f.restore(5, 5, &"b".repeat(64), false)
        };
        let (channel, socket) = attach(&f, &provider, &runtime, &current, true).await;
        let channel = channel.unwrap();
        let key = (f.handle.clone(), f.agent.agent_id.clone());
        let id = f.transport.state.lock().await.links[&key].id;
        if let Some(stamp) = f.transport.mutation_close_stamp(&key, 7).await {
            f.transport.close_link_at(key.clone(), stamp).await;
        }
        assert_eq!(
            f.transport
                .state
                .lock()
                .await
                .links
                .get(&key)
                .map(|link| link.id),
            (!known_agent).then_some(id),
            "an Agent Stop must preserve a link whose fence domain is unknown"
        );
        f.transport.retire(&f.handle).await.unwrap();
        drop((channel, socket));
    }
}

#[tokio::test]
async fn a_restart_issued_before_restore_can_finish_after_its_confirmed_attachment() {
    let (f, provider, runtime) = wire_fixture().await;
    let restart = f.restart(5, 5, &"a".repeat(64));
    let outstanding = f.issue(&restart).await;
    let restore = f.restore(7, 7, &"b".repeat(64), false);
    f.submit(&restore).await;
    let (original, original_socket) = attach(&f, &provider, &runtime, &restore, true).await;
    let original = original.unwrap();
    f.reply(outstanding, &restart).await;
    assert!(
        f.select(&restart).await.is_ok(),
        "local issue order must let the receiver verify the late Restart"
    );
    let (result, socket) = attach(&f, &provider, &runtime, &restart, true).await;
    let successor = result.expect("receiver confirmed the late Restart");
    assert!(f.select(&restore).await.is_err());
    f.transport.retire(&f.handle).await.unwrap();
    drop((original, original_socket, successor, socket));
}

#[tokio::test]
async fn rejected_restore_cannot_shield_the_agent_link_from_its_purge() {
    let (f, provider, runtime) = wire_fixture().await;
    let agent = f.restart(5, 5, &"a".repeat(64));
    let historical = f.restore(7, 7, &"b".repeat(64), false);
    f.submit(&agent).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &agent, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let link = f.transport.state.lock().await.links[&key].id;
    f.submit(&historical).await;
    assert!(attach(&f, &provider, &runtime, &historical, false)
        .await
        .0
        .is_err());
    let before_purge = f.transport.open_epochs(&key).await;
    let purge = f.purge(6, 6, &"c".repeat(64));
    let (late, late_socket) =
        attach_during(&f, &provider, &runtime, f.identity(&agent), true, async {
            assert_eq!(f.transport.state.lock().await.links[&key].id, link);
            f.submit(&purge).await;
        })
        .await;
    assert!(
        f.select(&agent).await.is_err(),
        "A6 must tombstone A5 despite a rejected S7"
    );
    assert_ne!(
        before_purge,
        f.transport.open_epochs(&key).await,
        "retiring a registered A5 must fence every opening captured on that link"
    );
    assert!(late.is_err(), "late A5 Ready must not register after A6");
    assert!(!f.transport.state.lock().await.links.contains_key(&key));
    assert!(attach(&f, &provider, &runtime, &historical, false)
        .await
        .0
        .is_err());
    assert!(!f.transport.state.lock().await.links.contains_key(&key));
    let (restored, restored_socket) = attach(&f, &provider, &runtime, &historical, true).await;
    let restored = restored.expect("S7 can register only on independent receiver confirmation");
    f.transport.retire(&key.0).await.unwrap();
    drop((channel, socket, late_socket, restored, restored_socket));
}

#[tokio::test]
async fn renewing_a_pending_restore_preserves_agent_ready_and_exact_stop() {
    let (f, provider, runtime) = wire_fixture().await;
    let agent = f.restart(5, 5, &"a".repeat(64));
    let historical = f.restore(7, 7, &"b".repeat(64), false);
    f.submit(&agent).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &agent, true).await;
    let channel = channel.unwrap();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    f.submit(&historical).await;
    let renewed = f.restore(7, 8, historical.0.authority().1, false);
    let (reopened, next_socket) = attach_during(
        &f,
        &provider,
        &runtime,
        f.identity(&agent),
        true,
        f.submit(&renewed),
    )
    .await;
    let reopened = reopened.expect("pending S7 renewal must preserve confirmed A5 Ready");
    let stamp = f.transport.mutation_close_stamp(&key, 6).await.unwrap();
    f.submit(&f.restore(7, 9, historical.0.authority().1, false))
        .await;
    f.transport.close_link_at(key.clone(), stamp).await;
    assert!(
        !f.transport.state.lock().await.links.contains_key(&key),
        "pending S7 renewal must preserve exact A5 Stop"
    );
    drop((channel, socket, reopened, next_socket));
}

#[tokio::test]
async fn pending_restore_renewal_fences_its_own_earlier_ready() {
    let (f, provider, runtime) = wire_fixture().await;
    let agent = f.restart(5, 5, &"a".repeat(64));
    let restore = f.restore(7, 7, &"b".repeat(64), false);
    f.submit(&agent).await;
    let (channel, socket) = attach(&f, &provider, &runtime, &agent, true).await;
    let channel = channel.unwrap();
    f.submit(&restore).await;
    let renewed = f.restore(7, 8, restore.0.authority().1, false);
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let link = f.transport.state.lock().await.links[&key].id;
    let (stale, stale_socket) = attach_during(
        &f,
        &provider,
        &runtime,
        f.identity(&restore),
        true,
        f.submit(&renewed),
    )
    .await;
    assert!(stale.is_err());
    assert_eq!(f.transport.state.lock().await.links[&key].id, link);
    let (current, next_socket) = attach(&f, &provider, &runtime, &renewed, true).await;
    let current = current.expect("renewed Restore can attach with its current authority");
    f.transport.retire(&key.0).await.unwrap();
    drop((channel, socket, stale_socket, current, next_socket));
}
