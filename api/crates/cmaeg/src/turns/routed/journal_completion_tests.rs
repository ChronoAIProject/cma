use super::*;
use crate::turns::routed::{
    delivery_tests::{accepted, stored},
    test_support::*,
    DispatchOutcome,
};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn combined_completion_and_release_is_one_atomic_write_and_public_complete_keeps_ownership() {
    for combined in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = accepted(&setup).await;
        acknowledge_no_effect(&setup, &mut lease, "resp_1", 0, true).await;
        let until = lease.state.ownership.until;
        let writes = setup.server.memory.writes.load(Ordering::SeqCst);
        if combined {
            assert!(setup
                .journal()
                .complete_for_executor(&mut lease, "resp_1")
                .await
                .unwrap());
            assert_eq!(lease.state.ownership.until, (setup.journal().clock)());
            assert_eq!(
                setup.journal().guard(&lease).await,
                Err(ExecutionError::LostLease)
            );
        } else {
            setup
                .journal()
                .complete(&mut lease, "resp_1")
                .await
                .unwrap();
            assert_eq!(lease.state.ownership.until, until);
            setup.journal().guard(&lease).await.unwrap();
        }
        assert_eq!(
            setup.server.memory.writes.load(Ordering::SeqCst) - writes,
            1
        );
        assert!(matches!(
            stored(&setup).await.phase,
            Phase::Completed {
                durable_cursor: Some(0),
                ..
            }
        ));
    }
}

#[tokio::test]
async fn lost_completion_receipt_keeps_completion_and_release_together_and_recovers_without_post() {
    for committed in [false, true] {
        for lost_read in [false, true] {
            let setup = Setup::new(supported()).await;
            let mut lease = accepted(&setup).await;
            acknowledge_no_effect(&setup, &mut lease, "resp_1", 0, true).await;
            let until = lease.state.ownership.until;
            setup
                .server
                .fault(setup.target().id.clone(), committed, lost_read);
            let receipt = setup
                .journal()
                .complete_for_executor(&mut lease, "resp_1")
                .await;
            assert_eq!(receipt.is_ok(), committed && !lost_read);
            let retained = stored(&setup).await;
            assert_eq!(matches!(retained.phase, Phase::Completed { .. }), committed);
            assert_eq!(
                retained.ownership.until,
                if committed {
                    (setup.journal().clock)()
                } else {
                    until
                }
            );
            // This fixture drops readback only after storing the write.
            if committed && lost_read {
                assert_eq!(receipt, Err(ExecutionError::Uncertain));
            } else if !committed {
                assert_eq!(receipt, Err(ExecutionError::LostLease));
            } else {
                assert_eq!(receipt, Ok(true));
            }
            setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
            match setup.dispatch().await.unwrap() {
                DispatchOutcome::Terminal(Phase::Completed { .. }) => assert!(committed),
                DispatchOutcome::Replay { mut lease, .. } => {
                    assert!(!committed);
                    assert!(setup
                        .journal()
                        .complete_for_executor(&mut lease, "resp_1")
                        .await
                        .unwrap());
                }
                _ => panic!("retained completion proof must settle without another provider start"),
            }
            let finished = stored(&setup).await;
            assert!(matches!(finished.phase, Phase::Completed { .. }));
            assert!(finished.ownership.until <= (setup.journal().clock)());
            assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn combined_completion_cannot_release_an_unsettled_or_successor_owned_turn() {
    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    assert_eq!(
        setup
            .journal()
            .complete_for_executor(&mut lease, "resp_1")
            .await,
        Err(ExecutionError::Invalid)
    );
    acknowledge_no_effect(&setup, &mut lease, "resp_1", 0, true).await;
    assert_eq!(
        setup
            .journal()
            .complete_for_executor(&mut lease, "different")
            .await,
        Err(ExecutionError::Invalid)
    );
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
    let successor = setup
        .journal()
        .claim(&setup.plan, setup.target(), "successor")
        .await
        .unwrap();
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    assert_eq!(
        setup
            .journal()
            .complete_for_executor(&mut lease, "resp_1")
            .await,
        Err(ExecutionError::LostLease)
    );
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    assert_eq!(stored(&setup).await.ownership, successor.state.ownership);
    assert!(matches!(stored(&setup).await.phase, Phase::Accepted { .. }));
}
