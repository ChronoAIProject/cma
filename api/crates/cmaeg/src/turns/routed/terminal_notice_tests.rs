use super::*;
use crate::turns::routed::{
    delivery_tests::{command, lane},
    test_support::{supported, Setup},
    Dispatcher,
};
use std::sync::atomic::Ordering;

fn dispatcher(
    setup: &Setup,
) -> (
    Dispatcher,
    tokio::sync::mpsc::Receiver<crate::delivery::intents::DeliveryCommand>,
) {
    let (delivery, replies) = lane(setup);
    (
        Dispatcher::new(
            setup.server.store(),
            setup.journal().clone(),
            setup.current.clone(),
            setup.port.clone(),
        )
        .with_readiness_acknowledgement(delivery.coordinator, "Working on it…", false)
        .with_failure_text("Configured failure reply"),
        replies,
    )
}

#[tokio::test]
async fn terminal_failure_receipt_survives_restart_without_a_second_send() {
    for outcome in [
        DeliveryOutcome::Confirmed {
            platform_message_id: Some("failure-message".into()),
        },
        DeliveryOutcome::Rejected {
            reason: "platform_refusal".into(),
        },
        DeliveryOutcome::Unknown {
            reason: "receipt_interrupted".into(),
        },
    ] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup.prepared().await;
        setup
            .journal()
            .transition(
                &mut lease,
                Phase::Refused {
                    code: "provider_validation_refused".into(),
                },
            )
            .await
            .unwrap();
        let (first, mut replies) = dispatcher(&setup);
        let (result, ()) = tokio::join!(
            first.deliver_terminal_notice(
                &setup.plan,
                setup.target(),
                &mut lease,
                "provider_validation_refused"
            ),
            async {
                let reply = command(&mut replies).await;
                assert_eq!(reply.source, ReplySource::Failure);
                assert_eq!(
                    reply.message.text.as_deref(),
                    Some("Configured failure reply")
                );
                let _permit = reply.gate.attempt().await.unwrap();
                assert!(reply.gate.commit());
                reply.receipt.send(receipt_for(outcome)).unwrap();
            }
        );
        result.unwrap();
        setup.journal().release(&mut lease).await.unwrap();
        let (restarted, mut replies) = dispatcher(&setup);
        let mut lease = setup
            .journal()
            .claim(&setup.plan, setup.target(), "restarted")
            .await
            .unwrap();
        restarted
            .deliver_terminal_notice(
                &setup.plan,
                setup.target(),
                &mut lease,
                "provider_validation_refused",
            )
            .await
            .unwrap();
        assert!(replies.try_recv().is_err());
        assert!(matches!(lease.state.phase, Phase::Refused { .. }));
    }
}

#[tokio::test]
async fn lost_terminal_failure_receipt_never_authorizes_a_blind_resend() {
    let setup = Setup::new(supported()).await;
    let mut lease = setup.prepared().await;
    setup
        .journal()
        .transition(
            &mut lease,
            Phase::Refused {
                code: "provider_validation_refused".into(),
            },
        )
        .await
        .unwrap();
    let (first, mut replies) = dispatcher(&setup);
    let mut sending = Box::pin(first.deliver_terminal_notice(
        &setup.plan,
        setup.target(),
        &mut lease,
        "provider_validation_refused",
    ));
    let reply = tokio::select! {
        result = &mut sending => panic!("send finished before receipt: {result:?}"),
        reply = command(&mut replies) => reply,
    };
    let _permit = reply.gate.attempt().await.unwrap();
    assert!(reply.gate.commit());
    // Abandon the worker after transport committed, before any receipt exists.
    drop(sending);
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
    let (restarted, mut replies) = dispatcher(&setup);
    let mut resumed = setup
        .journal()
        .claim(&setup.plan, setup.target(), "restarted")
        .await
        .unwrap();
    restarted
        .deliver_terminal_notice(
            &setup.plan,
            setup.target(),
            &mut resumed,
            "provider_validation_refused",
        )
        .await
        .unwrap();
    assert!(replies.try_recv().is_err());
}

#[tokio::test]
async fn ambiguous_provider_start_cannot_emit_refusal_or_timeout_failure() {
    let setup = Setup::new(supported()).await;
    let mut lease = setup.prepared().await;
    setup
        .journal()
        .transition(&mut lease, Phase::Unknown)
        .await
        .unwrap();
    let (dispatcher, mut replies) = dispatcher(&setup);
    for code in ["provider_validation_refused", "turn_timeout"] {
        dispatcher
            .deliver_terminal_notice(&setup.plan, setup.target(), &mut lease, code)
            .await
            .unwrap();
    }
    assert!(matches!(lease.state.phase, Phase::Unknown));
    assert!(replies.try_recv().is_err());
}

#[tokio::test]
async fn timeout_notice_requires_durable_timeout_and_never_follows_a_confirmed_answer() {
    let setup = Setup::new(supported()).await;
    let mut lease = setup.prepared().await;
    let (dispatcher, mut replies) = dispatcher(&setup);
    dispatcher
        .deliver_terminal_notice(&setup.plan, setup.target(), &mut lease, "turn_timeout")
        .await
        .unwrap();
    assert!(replies.try_recv().is_err());
    setup
        .journal()
        .transition(
            &mut lease,
            Phase::Accepted {
                response_id: "resp_accepted".into(),
                durable_cursor: None,
            },
        )
        .await
        .unwrap();
    let store = ReplyStore(setup.journal().clone(), lease.partition.clone());
    let operation = storage::hash(b"previous-answer");
    let Admission::Claimed(claim) = store
        .admit(&setup.plan, setup.target(), Kind::Automatic, operation)
        .await
        .unwrap()
    else {
        panic!("automatic answer claim");
    };
    store
        .finish(
            &claim,
            &receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }),
        )
        .await
        .unwrap();
    dispatcher
        .acknowledge_progress(&setup.plan.identity, &setup.target().id, &lease)
        .await
        .unwrap();
    assert!(replies.try_recv().is_err());
    let mut next = lease.state.clone();
    next.timed_out = true;
    setup.journal().commit(&mut lease, next).await.unwrap();
    dispatcher
        .deliver_terminal_notice(&setup.plan, setup.target(), &mut lease, "turn_timeout")
        .await
        .unwrap();
    assert!(replies.try_recv().is_err());
    assert!(matches!(lease.state.phase, Phase::Accepted { .. }));
}

#[tokio::test]
async fn progress_after_preparation_reuses_the_original_acknowledgement_attempt() {
    use crate::turns::routed::test_support::fixture;
    let request = fixture::request(
        |channel| {
            channel["routing"]["default_targets"] = serde_json::json!(["default"]);
            channel["reply"]["ack_after_ms"] = 100.into();
            channel["reply"]["sinks"] = serde_json::json!([{"type":"source"}]);
        },
        fixture::message("hello"),
    );
    let setup = Setup::with_request(supported(), request).await;
    let mut lease = setup.prepared().await;
    let (dispatcher, mut replies) = dispatcher(&setup);
    let current = setup.current.channel.lock().unwrap().clone();
    let ((), ()) = tokio::join!(
        dispatcher.acknowledge_readiness_wait(&setup.plan, setup.target(), &lease, current),
        async {
            let reply = command(&mut replies).await;
            assert_eq!(reply.source, ReplySource::Acknowledgement);
            let _permit = reply.gate.attempt().await.unwrap();
            assert!(reply.gate.commit());
            reply
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("progress".into()),
                }))
                .unwrap();
        }
    );
    setup
        .journal()
        .transition(
            &mut lease,
            Phase::Accepted {
                response_id: "resp_accepted".into(),
                durable_cursor: None,
            },
        )
        .await
        .unwrap();
    dispatcher
        .acknowledge_progress(&setup.plan.identity, &setup.target().id, &lease)
        .await
        .unwrap();
    assert!(replies.try_recv().is_err());
}
