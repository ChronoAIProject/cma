use super::{executor_durable_test_support::Durable, scheduler::Disposition, *};
use crate::activity::{Change, ConsumerState};
use std::sync::atomic::Ordering;

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn durable_historical_expiry_preserves_uncertain_starts_across_executors() {
    for phase in [
        Phase::Pending,
        Phase::Prepared,
        Phase::Starting,
        Phase::Unknown,
    ] {
        let f = Durable::new().await;
        let mut old_lease = f.prepared(phase.clone()).await;
        f.historical_journal()
            .release(&mut old_lease)
            .await
            .unwrap();
        let original = f.state().await;
        f.discover().await;
        for _ in 0..2 {
            let (executor, mut sends, work) = f.executor();
            assert!(matches!(
                executor.execute(&work).await,
                Disposition::Settled
            ));
            assert!(sends.try_recv().is_err());
        }
        let retained = f.state().await;
        if matches!(phase, Phase::Pending | Phase::Prepared) {
            assert!(
                matches!(retained.phase, Phase::Refused { ref code } if code == super::expiry::EXPIRED_BEFORE_START)
            );
            assert_eq!(f.consumer().await, ConsumerState::Failed);
        } else {
            assert_eq!(retained.phase, original.phase);
            f.discover().await;
        }
        assert!(retained.body == original.body);
        assert_eq!(retained.request_hash, original.request_hash);
        assert_eq!(retained.event_expires_at, original.event_expires_at);
        assert!(f
            .journal()
            .transition(&mut old_lease, Phase::Prepared)
            .await
            .is_err());
        assert!(f.http.seen().is_empty());
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn durable_authority_denial_retains_accepted_identity_and_restoration_uses_get_only() {
    let mut f = Durable::new().await;
    let DispatchOutcome::Replay {
        mut lease,
        response_id,
        body,
        ..
    } = f
        .port(f.historical_journal())
        .dispatcher()
        .dispatch(&f.plan.identity, &f.target().id, "historical-start")
        .await
        .unwrap()
    else {
        panic!("accepted response")
    };
    f.historical_journal().release(&mut lease).await.unwrap();
    let original = f.state().await;
    assert_eq!(
        f.http.seen().iter().filter(|r| r.method == "POST").count(),
        1
    );
    f.current.revoke_at.store(0, Ordering::SeqCst);
    let before = f.http.seen().len();
    for _ in 0..2 {
        f.discover().await;
        let (executor, mut sends, work) = f.executor();
        assert!(matches!(
            executor.execute(&work).await,
            Disposition::Settled
        ));
        assert_eq!(f.state().await.phase, original.phase);
        assert!(f.state().await.body == original.body);
        assert!(sends.try_recv().is_err());
    }
    assert_eq!(f.http.seen().len(), before);
    takeover(&mut f).await;
    f.current.revoke_at.store(usize::MAX, Ordering::SeqCst);
    f.http.memory.lock().unwrap().config.replay_frames = Some(vec![serde_json::json!({
        "type":"response.completed","sequence_number":0,"response":{
            "id":response_id,"object":"response","status":"completed",
            "conversation":{"id":"agt_native"},"metadata":{},"output":[]
        }
    })]);
    let (executor, mut sends, work) = f.executor();
    assert!(matches!(
        executor.execute(&work).await,
        Disposition::Settled
    ));
    // Expired platform capability still forbids delivery, even after GET reattachment.
    assert_eq!(f.state().await.phase, original.phase);
    assert!(f.journal().guard(&lease).await.is_err());
    assert!(sends.try_recv().is_err());
    let seen = f.http.seen();
    assert_eq!(seen.iter().filter(|r| r.method == "POST").count(), 1);
    assert!(seen[before..].iter().all(|r| r.method == "GET"));
    assert!(seen[before..].iter().any(|r| r.uri.contains(&response_id)));
    assert!(f.state().await.body == original.body);
    assert_eq!(
        super::storage::hash(&super::storage::bytes(&body).unwrap()),
        original.body.as_ref().unwrap().hash
    );
    drop(executor);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn durable_terminal_activity_repairs_a_failed_checkpoint_after_restart() {
    let f = Durable::new().await;
    let mut lease = f.prepared(Phase::Prepared).await;
    // Crash after terminal persistence but before activity observation or FIFO completion.
    let journal = f.journal();
    assert!(journal.expire_pending(&mut lease).await.unwrap().is_some());
    let (delivery, mut sends) = f.delivery(journal.clone());
    // A missing channel record prevents a fresh observer from recovering its authority.
    let channel = f.current.channel.lock().unwrap().clone();
    let record = &channel.pointer.record_id;
    f.records.delete(record, 1).await.unwrap();
    delivery
        .report_expired_before_start(&f.plan.identity, &f.target().id)
        .await
        .unwrap();
    assert_eq!(f.consumer().await, ConsumerState::Queued);
    f.records
        .put(
            record,
            &f.plan.identity.owner,
            &cmaeg_core::seal::seal_blob(
                &f.database.keys(),
                channel.definition.to_blob_json().to_string().as_bytes(),
            )
            .unwrap(),
            None,
        )
        .await
        .unwrap();
    f.node.lose_work(&f.target().id).await.unwrap();
    f.discover().await;
    let (executor, mut retry_sends, work) = f.executor();
    assert!(matches!(
        executor.execute(&work).await,
        Disposition::Settled
    ));
    assert_eq!(f.consumer().await, ConsumerState::Failed);
    for _ in 0..2 {
        f.activity()
            .change(
                record.as_str(),
                f.plan.identity.event_id.as_str(),
                &Change::state("default", ConsumerState::Queued, None),
            )
            .await
            .unwrap();
        let (restored, _) = f.delivery(f.journal());
        restored
            .report_expired_before_start(&f.plan.identity, &f.target().id)
            .await
            .unwrap();
        assert_eq!(f.consumer().await, ConsumerState::Failed);
    }
    assert!(journal
        .transition(&mut lease, Phase::Prepared)
        .await
        .is_err());
    assert!(sends.try_recv().is_err());
    assert!(retry_sends.try_recv().is_err());
    assert!(f.http.seen().is_empty());
    drop(executor);
    drop(delivery);
    drop(journal);
    f.cleanup().await;
}

async fn takeover(f: &mut Durable) {
    drop(f.node.worker.take());
    f.node = f.database.node(32).await;
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let journal = f.journal();
            match journal.claim(&f.plan, f.target(), "successor").await {
                Ok(mut lease) => {
                    journal.release(&mut lease).await.unwrap();
                    break;
                }
                Err(ExecutionError::Busy | ExecutionError::LostLease) => {}
                Err(error) => panic!("takeover failed: {error:?}"),
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("successor must acquire after the old membership expires");
    f.discover().await;
}
