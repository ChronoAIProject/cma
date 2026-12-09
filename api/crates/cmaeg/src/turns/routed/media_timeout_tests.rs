use super::*;
use crate::{
    delivery::{durable::receipt_for, intents::DeliveryOutcome},
    turns::routed::{media_delivery::summary, ExecutionError},
};

fn time_out_parent(f: &Fixture) {
    f.setup.server.change(&f.setup.target().id, |value| {
        value["timed_out"] = true.into();
    });
}

#[tokio::test]
async fn timeout_fences_queued_media_reply_and_preserves_accepted_response_receipt() {
    let mut f = Fixture::kind(false).await;
    let (result, ()) = tokio::join!(
        f.delivery
            .deliver(&f.setup.plan, f.setup.target(), &mut f.lease),
        async {
            let command = f._rx.recv().await.unwrap();
            let crate::delivery::intents::DeliveryCommand::DurableReply(reply) = command else {
                panic!("durable media reply");
            };
            f.setup.server.change(&f.setup.target().id, |value| {
                value["timed_out"] = true.into();
            });
            let refusal = reply
                .gate
                .attempt()
                .await
                .err()
                .expect("parent timeout closes media send");
            reply.receipt.send(receipt_for(refusal.outcome())).unwrap();
        }
    );
    result.unwrap();
    let state = f
        .store
        .media_response(&f.lease, MediaContinuationKind::Original)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.response_id, "resp_accepted");
    assert!(matches!(
        state.native,
        NativeOutcome::Settled {
            outcome: DeliveryOutcome::Rejected { .. }
        }
    ));
    assert_eq!(
        f.lease.state().supplements[0]
            .admission
            .as_ref()
            .unwrap()
            .response_id,
        "resp_accepted"
    );
    assert!(matches!(
        f.delivery
            .deliver(&f.setup.plan, f.setup.target(), &mut f.lease)
            .await,
        Err(ExecutionError::Expired)
    ));
    assert!(f._rx.try_recv().is_err());
}

#[tokio::test]
async fn timeout_keeps_unknown_media_evidence_and_suppresses_custom_output() {
    let mut f = Fixture::new().await;
    let mut state = f
        .store
        .freeze_media_response(
            &f.lease,
            MediaContinuationKind::Original,
            "completed",
            "retained media answer",
            None,
        )
        .await
        .unwrap();
    state.native = NativeOutcome::Unknown;
    f.store
        .record_media_response(&f.lease, &mut state)
        .await
        .unwrap();
    let before = super::super::storage::bytes(&state).unwrap();
    time_out_parent(&f);
    assert!(matches!(
        f.delivery
            .deliver(&f.setup.plan, f.setup.target(), &mut f.lease)
            .await,
        Err(ExecutionError::Expired)
    ));
    let retained = f
        .store
        .media_response(&f.lease, MediaContinuationKind::Original)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary(&retained), "unknown");
    assert_eq!(before, super::super::storage::bytes(&retained).unwrap());
    assert_eq!(retained.response_id, "resp_accepted");
    assert!(f.http.seen().is_empty());
    assert!(f._rx.try_recv().is_err());
}

#[tokio::test]
async fn timeout_media_closure_cannot_restore_original_answer_text() {
    let mut f = Fixture::new().await;
    let event = super::super::model::delivery_event(&f.setup.plan, f.setup.target());
    f.custom.local_response(
        &event,
        &CustomStreamEffect::Completed {
            final_text: Some("original answer before media settled".into()),
        },
        "resp_1",
    );
    time_out_parent(&f);
    f.store
        .refuse(&mut f.lease, "parent_timed_out")
        .await
        .unwrap();
    f.store.release(&mut f.lease).await.unwrap();
    f.delivery
        .finish(&f.setup.plan, f.setup.target())
        .await
        .unwrap();
    let stream = f.stream().await;
    let terminal = stream.split("event: cmaeg.failed\n").nth(1).unwrap();
    assert!(terminal.contains("turn_timeout"), "{stream}");
    assert!(
        !terminal.contains("original answer before media settled"),
        "{stream}"
    );
    assert!(
        !terminal.contains("event: cmaeg.media.response"),
        "{stream}"
    );
}
