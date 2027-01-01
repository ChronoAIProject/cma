//! Per-domain receipt order and bounded reservations.
use super::*;

async fn restore_then_restart(restore_fence: u64) {
    let (fixture, provider, runtime) = wire_fixture().await;
    let batch_id = "b".repeat(64);
    let batch = fixture.restore(restore_fence, restore_fence, &batch_id, false);
    let restart = fixture.restart(5, 5, &"d".repeat(64));
    fixture.submit(&batch).await;
    fixture.submit(&restart).await;
    assert_eq!(
        fixture
            .transport
            .cached_attachment_receipt(&fixture.handle, &fixture.agent.agent_id)
            .await
            .unwrap()
            .rt_op_id,
        batch_id,
        "an acknowledgement alone must preserve the selected Restore"
    );
    let (result, server) = attach(&fixture, &provider, &runtime, &restart, true).await;
    let channel = result.expect("receiver confirmed the Restart");
    assert!(
        matches!(fixture.select(&restart).await, Ok(Some(_))),
        "acknowledged Agent Restart must replace the Sandbox restore attachment"
    );
    let renewed = fixture.restore(restore_fence, 11, &batch_id, false);
    fixture.submit(&renewed).await;
    assert!(
        fixture.select(&batch).await.is_err(),
        "renewed Restore cannot resurrect its attachment"
    );
    let selected = fixture.select(&restart).await.unwrap().unwrap();
    assert_eq!(selected.rt_op_id, restart.0.authority().1);
    assert_eq!(selected.authority_fence, 5);
    assert_eq!(selected.stream_id, Some(uuid::Uuid::from_u128(1)));
    assert_eq!(
        fixture
            .transport
            .cached_attachment_receipt(&fixture.handle, &fixture.agent.agent_id)
            .await
            .unwrap()
            .rt_op_id,
        selected.rt_op_id
    );
    let next_batch = fixture.restore(restore_fence + 1, 12, &"e".repeat(64), false);
    fixture.submit(&next_batch).await;
    let (next, next_socket) = attach(&fixture, &provider, &runtime, &next_batch, true).await;
    let next = next.expect("the verified Sandbox successor replaces the Agent connection");
    assert!(fixture.select(&restart).await.is_err());
    fixture.transport.retire(&fixture.handle).await.unwrap();
    drop((channel, server, next, next_socket));
}

#[tokio::test]
async fn restore_seven_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(7).await;
}

#[tokio::test]
async fn restore_five_then_agent_restart_five_selects_the_restart_receipt() {
    restore_then_restart(5).await;
}

#[tokio::test]
async fn late_restore_success_and_fault_preserve_the_newer_restart() {
    for fault in [false, true] {
        let fixture = Fixture::new();
        let batch = fixture.restore(7, 7, &"b".repeat(64), fault);
        let pending = fixture.issue(&batch).await;
        let restart = fixture.restart(5, 5, &"d".repeat(64));
        fixture.submit(&restart).await;
        fixture.reply(pending, &batch).await;
        fixture.submit(&batch).await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "delayed Sandbox outcome must preserve the later issued Agent Restart"
        );
        fixture
            .submit(&fixture.restore(6, 15, &"a".repeat(64), false))
            .await;
        assert!(
            fixture.select(&restart).await.is_ok(),
            "late Restore still bounds older Sandbox origins"
        );
    }
}

#[tokio::test]
async fn cross_domain_purge_preserves_restore_until_receiver_proves_a_successor() {
    let fixture = Fixture::new();
    let batch = fixture.restore(7, 7, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    let purge_id = "c".repeat(64);
    let purge = fixture.purge(5, 5, &purge_id);
    fixture.submit(&purge).await;
    assert!(
        fixture.select(&batch).await.is_ok(),
        "a historical Purge cannot invalidate another domain without receiver proof"
    );
    fixture.submit(&batch).await;
    assert!(
        fixture.select(&purge).await.is_err(),
        "a purge receipt cannot authorize an attachment"
    );
    let next = fixture.restart(6, 6, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture.submit(&fixture.purge(5, 19, &purge_id)).await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "renewed historical purge cannot remove its successor"
    );
}

#[tokio::test]
async fn unproved_batch_fault_preserves_the_agent_and_late_replay() {
    let fixture = Fixture::new();
    let restart = fixture.restart(9, 9, &"a".repeat(64));
    let pending = fixture.issue(&restart).await;
    fixture.submit(&restart).await;
    let fault = fixture.restore(5, 5, &"b".repeat(64), true);
    fixture.submit(&fault).await;
    assert!(
        fixture.select(&restart).await.is_ok(),
        "a per-slot fault lacks current cross-domain invalidation proof"
    );
    fixture.reply(pending, &restart).await;
    assert!(
        fixture.select(&fault).await.is_err(),
        "a fault cannot publish a restored conversation"
    );
    let successor = fixture.restart(10, 10, &"c".repeat(64));
    fixture.submit(&successor).await;
    fixture.submit(&fault).await;
    assert!(fixture.select(&successor).await.is_ok());
}

#[tokio::test]
async fn same_domain_origin_and_authority_survive_a_sandbox_handoff() {
    let fixture = Fixture::new();
    let restart = fixture.restart(7, 9, &"a".repeat(64));
    fixture.submit(&restart).await;
    let batch = fixture.restore(15, 15, &"b".repeat(64), false);
    fixture.submit(&batch).await;
    fixture
        .submit(&fixture.restart(6, 20, &"c".repeat(64)))
        .await;
    fixture
        .submit(&fixture.restart(8, 8, &"d".repeat(64)))
        .await;
    assert!(
        fixture.select(&batch).await.is_ok(),
        "stale Agent origins and lower Agent authority stay fenced across Restore"
    );
    let next = fixture.restart(8, 10, &"d".repeat(64));
    fixture.submit(&next).await;
    fixture
        .submit(&fixture.restart(7, 20, &"a".repeat(64)))
        .await;
    assert!(
        fixture.select(&next).await.is_ok(),
        "valid Agent successor must survive stale same-domain replay"
    );
}

#[tokio::test]
async fn unproved_purge_preserves_the_restored_link_and_its_later_replacement() {
    let f = Fixture::new();
    let key = (f.handle.clone(), f.agent.agent_id.clone());
    let register = async |domain, fence| {
        let epochs = f.transport.open_epochs(&key).await;
        let (updates, receive) = tokio::sync::mpsc::channel(4);
        let (opened, socket) =
            crate::hosted::live::acp::tests::open_idle_fixture(key.1.as_str(), updates).await;
        let authority = LinkAuthority {
            fence,
            receipt_domain: Some(domain),
        };
        let channel = f
            .transport
            .register_link_with_fence(key.clone(), epochs, opened, None, Some(authority), None)
            .await
            .unwrap();
        (channel, socket, receive)
    };
    f.submit(&f.restore(7, 7, &"b".repeat(64), false)).await;
    let original = register(AttachmentDomain::Sandbox, 7).await;
    let purge_id = "c".repeat(64);
    let purge = f.purge(5, 5, &purge_id);
    let pending = f.issue(&purge).await;
    f.submit(&purge).await;
    assert!(
        f.transport.state.lock().await.links.contains_key(&key),
        "without current receiver evidence Agent Purge must preserve the registered Restore link"
    );
    f.submit(&f.restart(6, 6, &"d".repeat(64))).await;
    let replacement = register(AttachmentDomain::Agent, 6).await;
    let id = f.transport.state.lock().await.links[&key].id;
    f.reply(pending, &purge).await;
    f.submit(&f.purge(5, 21, &purge_id)).await;
    assert_eq!(
        f.transport.state.lock().await.links[&key].id,
        id,
        "a delayed or renewed purge must preserve the replacement socket"
    );
    f.transport.retire(&key.0).await.unwrap();
    drop((original, replacement));
}

#[tokio::test]
async fn cross_domain_eviction_preserves_pending_operations_and_the_replay_horizon() {
    use super::super::super::binding::ATTACHMENT_OPERATION_HISTORY;
    let f = Fixture::new();
    let restore = f.restore(7, 7, &"a".repeat(64), false);
    let mut pending = Vec::new();
    for n in 0..ATTACHMENT_OPERATION_HISTORY {
        pending.push(f.issue(&f.restart(9, 9, &format!("{n:064x}"))).await);
    }
    let reserve_restore = || {
        let (_, id, proof) = restore.0.authority();
        f.transport
            .attachment_mutation(&f.handle, &restore.0, proof.unwrap(), id)
    };
    assert!(
        reserve_restore().await.is_err(),
        "in-flight requests must keep their original stamps"
    );
    drop(pending);
    f.submit(&restore).await;
    let old = f.restart(9, 20, &format!("{:064x}", 0));
    let (_, id, proof) = old.0.authority();
    assert!(
        f.transport
            .attachment_mutation(&f.handle, &old.0, proof.unwrap(), id)
            .await
            .is_err(),
        "evicted Agent operation cannot return with a fresh sequence"
    );
    let next = f.restart(10, 10, &"c".repeat(64));
    f.submit(&next).await;
    f.submit(&restore).await;
    assert!(f.select(&next).await.is_ok());
}
