use super::*;
use crate::turns::routed::{
    adapter_test_server::HttpServer,
    delivery_tests::stored,
    executor_tests::{executor, frames},
    test_support::*,
    DispatchOutcome,
};

#[tokio::test]
async fn association_survives_empty_error_and_bounded_replay_before_any_frame_commit() {
    for scenario in 0..4 {
        let setup = Setup::new(supported()).await;
        let http = HttpServer::start().await;
        {
            let mut memory = http.memory.lock().unwrap();
            memory.config.replay_frames = Some(if scenario == 2 { frames() } else { vec![] });
            if scenario == 1 {
                memory.config.replay_tail =
                    "event: error\ndata: {\"type\":\"error\",\"sequence_number\":99}\n\n".into();
            }
            if scenario == 3 {
                memory.config.replay_frames = Some(frames());
                memory.config.replay_frame_delay = Duration::from_millis(30);
            }
        }
        let (mut runner, mut sends, work) = executor(&setup, &http);
        if scenario >= 2 {
            runner.frame_limit = 0;
        }
        assert!(matches!(runner.execute(&work).await, Disposition::Retry(_)));
        let retained = stored(&setup).await;
        assert!(retained.projection.is_some());
        assert!(matches!(
            retained.phase,
            routed::Phase::Accepted {
                durable_cursor: None,
                ..
            }
        ));
        let DispatchOutcome::Replay { lease, .. } = setup.dispatch().await.unwrap() else {
            panic!("retained response")
        };
        let projection = setup
            .journal()
            .load_projection(&lease)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(projection.native_agent_id.as_deref(), Some("agt_native"));
        assert!(projection.last.is_none());
        assert!(sends.try_recv().is_err());
        assert_eq!(
            http.seen()
                .iter()
                .filter(|request| request.method == "POST")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn buffered_frame_persists_the_association_without_a_separate_projection_write() {
    use crate::turns::routed::{
        delivery_tests::{accepted, lane},
        replay_batch::NoEffectBatch,
    };
    use std::sync::atomic::Ordering;

    let setup = Setup::new(supported()).await;
    let mut lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let (delivery, _) = lane(&setup);
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let mut projection = ReplayProjection::new("resp_1".into());
    projection.native_agent_id = Some("agt_native".into());
    let mut pending = Some(PendingAssociation {
        projection: projection.clone(),
        previous: lease.state.projection.clone(),
    });
    let mut batch = NoEffectBatch::new(&lease, &projection).unwrap().unwrap();
    assert!(batch
        .push(
            recovery_frame("resp_1", 0, false),
            context.body(),
            false,
            false,
            "failed"
        )
        .unwrap()
        .is_none());
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    delivery
        .settle_no_effect_batch(&context, &mut lease, &batch)
        .await
        .unwrap();
    persist_association(&mut pending, setup.journal(), &mut lease)
        .await
        .unwrap();
    assert!(pending.is_none());
    assert_eq!(
        setup.server.memory.writes.load(Ordering::SeqCst) - writes,
        1
    );
    let retained = setup
        .journal()
        .load_projection(&lease)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.native_agent_id.as_deref(), Some("agt_native"));
    assert_eq!(retained.last.unwrap().sequence, 0);
}
