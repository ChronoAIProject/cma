use super::*;
use crate::turns::routed::test_support::{supported, Setup};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn empty_close_inserts_without_reading_and_blocks_late_admission() {
    let setup = Setup::new(supported()).await;
    let store = ReplyStore(setup.journal().clone(), None);
    let id = store.empty(&setup.plan, setup.target()).unwrap().id;
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    assert_eq!(
        store.close(&setup.plan, setup.target()).await.unwrap(),
        ToolReplyStatus::None
    );
    assert_eq!(
        setup.server.memory.writes.load(Ordering::SeqCst) - writes,
        1
    );
    assert!(!setup
        .server
        .memory
        .interaction_reads
        .lock()
        .unwrap()
        .contains_key(&id));
    assert!(matches!(
        store
            .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
            .await
            .unwrap(),
        Admission::Closed
    ));
}

#[tokio::test]
async fn close_conflict_preserves_pending_unknown_and_confirmed_attempts() {
    for confirmed in [false, true] {
        let setup = Setup::new(supported()).await;
        let store = ReplyStore(setup.journal().clone(), None);
        let Admission::Claimed(claim) = store
            .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
            .await
            .unwrap()
        else {
            panic!("claimed")
        };
        assert_eq!(
            store.close(&setup.plan, setup.target()).await.unwrap(),
            ToolReplyStatus::Pending
        );
        assert!(
            !store
                .load(&setup.plan, setup.target())
                .await
                .unwrap()
                .closed
        );
        if confirmed {
            store
                .finish(
                    &claim,
                    &crate::delivery::durable::receipt_for(DeliveryOutcome::Confirmed {
                        platform_message_id: Some("fixture".into()),
                    }),
                )
                .await
                .unwrap();
            assert_eq!(
                store.close(&setup.plan, setup.target()).await.unwrap(),
                ToolReplyStatus::Confirmed
            );
            assert!(
                store
                    .load(&setup.plan, setup.target())
                    .await
                    .unwrap()
                    .closed
            );
        } else {
            setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
            assert_eq!(
                store.close(&setup.plan, setup.target()).await.unwrap(),
                ToolReplyStatus::Unknown
            );
            assert!(
                !store
                    .load(&setup.plan, setup.target())
                    .await
                    .unwrap()
                    .closed
            );
        }
    }
}

#[tokio::test]
async fn uncertain_insert_requires_authenticated_exact_readback() {
    for (stored, lost_read) in [(false, false), (true, false), (true, true)] {
        let setup = Setup::new(supported()).await;
        let store = ReplyStore(setup.journal().clone(), None);
        let id = store.empty(&setup.plan, setup.target()).unwrap().id;
        setup.server.fault(id, stored, lost_read);
        let result = store.close(&setup.plan, setup.target()).await;
        assert_eq!(
            result,
            if stored && !lost_read {
                Ok(ToolReplyStatus::None)
            } else {
                Err(ExecutionError::Uncertain)
            }
        );
        assert_eq!(
            store
                .load(&setup.plan, setup.target())
                .await
                .unwrap()
                .closed,
            stored
        );
    }
}

#[tokio::test]
async fn uncertain_close_rejects_a_different_or_unauthenticated_record() {
    for corrupt in [false, true] {
        let setup = Setup::new(supported()).await;
        let store = ReplyStore(setup.journal().clone(), None);
        let record = store.empty(&setup.plan, setup.target()).unwrap();
        store.save(&record).await.unwrap();
        if corrupt {
            setup
                .server
                .memory
                .rows
                .lock()
                .unwrap()
                .get_mut(&record.id)
                .unwrap()
                .blob = b"invalid ciphertext".to_vec();
        }
        setup.server.fault(record.id, false, false);
        assert_eq!(
            store.close(&setup.plan, setup.target()).await,
            Err(if corrupt {
                ExecutionError::Uncertain
            } else {
                ExecutionError::LostLease
            })
        );
    }
}
