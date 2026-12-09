use super::*;
use crate::turns::routed::{
    adapter_test_server::HttpServer,
    delivery_tests::{accepted, lane},
    executor_tests::executor,
    projection_store_tests::delta,
    test_support::*,
    tool_reply_store::{Admission, Kind, ReplyStore},
};
use tokio::sync::mpsc;

#[tokio::test]
async fn ready_drain_respects_frame_byte_time_bounds_and_preserves_boundary_errors() {
    let setup = Setup::new(supported()).await;
    let lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let (delivery, _) = lane(&setup);
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    let http = HttpServer::start().await;
    let (runner, _, _) = executor(&setup, &http);
    for scenario in 0..6 {
        let (tx, mut receiver) = mpsc::channel(32);
        let (first, remaining, until, expected) = match scenario {
            0 => {
                for sequence in 1..18 {
                    tx.send(Ok(delta(sequence, "text"))).await.unwrap();
                }
                (
                    delta(0, "text"),
                    64,
                    Instant::now() + Duration::from_secs(60),
                    16,
                )
            }
            1 => {
                tx.send(Ok(delta(1, "later"))).await.unwrap();
                (
                    delta(0, "first"),
                    1,
                    Instant::now() + Duration::from_secs(60),
                    1,
                )
            }
            2 => {
                tx.send(Ok(delta(1, &"large".repeat(7000)))).await.unwrap();
                (
                    delta(0, &"large".repeat(7000)),
                    16,
                    Instant::now() + Duration::from_secs(60),
                    1,
                )
            }
            3 => {
                tx.send(Err(crate::providers::ProviderError::Unavailable(
                    "stream interrupted".into(),
                )))
                .await
                .unwrap();
                (
                    delta(0, "first"),
                    16,
                    Instant::now() + Duration::from_secs(60),
                    1,
                )
            }
            4 => {
                tx.send(Ok(delta(1, "later"))).await.unwrap();
                (delta(0, "first"), 16, Instant::now(), 0)
            }
            _ => (
                delta(0, "first"),
                16,
                Instant::now() + Duration::from_secs(60),
                1,
            ),
        };
        let mut frames = ReplayFrames::new(&mut receiver);
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            runner.collect_ready_frames(
                &context,
                &lease,
                &ReplayProjection::new("resp_1".into()),
                first,
                &mut frames,
                BatchWindow { remaining, until },
            ),
        )
        .await
        .expect("ready drain never waits to fill a batch")
        .unwrap();
        match result {
            ReadyFrames::Batch(batch) => assert_eq!(batch.count(), expected),
            ReadyFrames::One(frame) => {
                assert_eq!(expected, 0);
                assert_eq!(frame.sequence_number, 0);
            }
        }
        if scenario == 5 {
            assert!(frames.ready().is_none());
            continue;
        }
        let boundary = frames.recv().await.unwrap();
        if scenario == 3 {
            assert!(
                matches!(boundary, Err(crate::providers::ProviderError::Unavailable(reason)) if reason == "stream interrupted")
            );
        } else {
            assert_eq!(
                boundary.unwrap().sequence_number,
                if scenario == 0 { 16 } else { 1 }
            );
        }
    }
    assert!(http.seen().is_empty());
}

#[tokio::test]
async fn pending_tool_keeps_terminal_frame_for_the_ordinary_receipt_path() {
    let setup = Setup::with_request(
        supported(),
        fixture::request(
            |value| {
                fixture::targets(value);
                value["reply"]["auto_final"] = false.into();
            },
            fixture::message("batch"),
        ),
    )
    .await;
    let lease = accepted(&setup).await;
    let body = setup.journal().body(&lease).await.unwrap();
    let (delivery, _) = lane(&setup);
    let context = delivery
        .capture_replay(&setup.plan.identity, &setup.target().id, &lease, body)
        .await
        .unwrap();
    assert!(matches!(
        ReplyStore(setup.journal().clone(), None)
            .admit(&setup.plan, setup.target(), Kind::Tool, "a".repeat(64))
            .await
            .unwrap(),
        Admission::Claimed(_)
    ));
    let http = HttpServer::start().await;
    let (runner, _, _) = executor(&setup, &http);
    let (tx, mut receiver) = mpsc::channel(4);
    tx.send(Ok(delta(1, "answer"))).await.unwrap();
    tx.send(Ok(recovery_frame("resp_1", 2, true)))
        .await
        .unwrap();
    let mut frames = ReplayFrames::new(&mut receiver);
    let ReadyFrames::Batch(batch) = runner
        .collect_ready_frames(
            &context,
            &lease,
            &ReplayProjection::new("resp_1".into()),
            recovery_frame("resp_1", 0, false),
            &mut frames,
            BatchWindow {
                remaining: 16,
                until: Instant::now() + Duration::from_secs(60),
            },
        )
        .await
        .unwrap()
    else {
        panic!("ready no-effect prefix");
    };
    assert_eq!(batch.count(), 2);
    assert_eq!(batch.last().sequence_number, 1);
    assert_eq!(frames.recv().await.unwrap().unwrap().sequence_number, 2);
    assert!(lease.state.projection.is_none());
}
