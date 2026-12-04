use super::{test_support::*, *};
use crate::{channels::resolver::ResolvedChannel, ingress::routing_store::EventIdentity};
use futures_util::future::BoxFuture;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::Notify;

struct HeldAuthority {
    inner: Arc<Current>,
    first: AtomicBool,
    entered: Notify,
    release: Notify,
}
impl Authority for HeldAuthority {
    fn current<'a>(
        &'a self,
        identity: &'a EventIdentity,
    ) -> BoxFuture<'a, Result<Arc<ResolvedChannel>, ExecutionError>> {
        Box::pin(async move {
            if self.first.swap(false, Ordering::SeqCst) {
                self.entered.notify_one();
                self.release.notified().await;
            }
            self.inner.current(identity).await
        })
    }
}

#[tokio::test]
async fn stalled_media_authority_cannot_be_overtaken_by_later_text() {
    dispatch_pair(false).await;
}

#[tokio::test]
async fn cancelled_media_authority_releases_later_text() {
    dispatch_pair(true).await;
}

async fn dispatch_pair(cancel_media: bool) {
    let mut media = fixture::request(fixture::targets, fixture::message("media"));
    if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
        &mut media.activity.kind
    {
        attachments.push(super::builder_test_media::attachment());
    }
    let digest = cmaeg_core::seal::event_ref::activity_digest(&media.activity);
    fixture::rewrite_ref(&mut media, |event| event.activity_sha256 = Some(digest));
    let setup = Setup::with_request(supported(), media).await;
    let mut text = fixture::request(fixture::targets, fixture::message("text"));
    text.activity.event_id = cmaeg_core::ids::EventId::new("later-text").unwrap();
    let event_id = text.activity.event_id.clone();
    let digest = cmaeg_core::seal::event_ref::activity_digest(&text.activity);
    fixture::rewrite_ref(&mut text, |event| {
        event.event_id = event_id;
        event.activity_sha256 = Some(digest);
    });
    let candidate = crate::ingress::routing_store::Candidate::prepare(
        &text,
        &fixture::routed(&text),
        b"text",
        &fixture::keys(),
        fixture::NOW,
    )
    .unwrap();
    let plan = setup.server.store().admit(&candidate).await.unwrap();
    assert_eq!(
        setup.target().launch.event.conversation_id,
        plan.targets[0].launch.event.conversation_id
    );
    let authority = Arc::new(HeldAuthority {
        inner: setup.current.clone(),
        first: AtomicBool::new(true),
        entered: Notify::new(),
        release: Notify::new(),
    });
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        setup.journal().clone(),
        authority.clone(),
        setup.port.clone(),
    );
    let mut media =
        Box::pin(dispatcher.dispatch(&setup.plan.identity, &setup.target().id, "media-worker"));
    if cancel_media {
        tokio::select! {
            _ = &mut media => panic!("media authority must remain held"),
            () = authority.entered.notified() => {},
        }
        drop(media);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            dispatcher.dispatch(&plan.identity, &plan.targets[0].id, "text-worker"),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(result, DispatchOutcome::Replay { .. }));
        let starts = setup.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(
            serde_json::from_slice::<FrozenTurn>(&starts[0].0)
                .unwrap()
                .event_context
                .activity
                .event_id,
            plan.identity.event_id
        );
        return;
    }
    let text = async {
        authority.entered.notified().await;
        let dispatch = dispatcher.dispatch(&plan.identity, &plan.targets[0].id, "text-worker");
        tokio::pin!(dispatch);
        tokio::select! {
            biased;
            result = &mut dispatch => { authority.release.notify_one(); result }
            () = async {
                while setup.port.prepares.load(Ordering::SeqCst) == 0 {
                    tokio::task::yield_now().await;
                }
                authority.release.notify_one();
            } => dispatch.await,
        }
    };
    let (media, text) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(media, text)
    })
    .await
    .unwrap();
    assert!(matches!(media.unwrap(), DispatchOutcome::Replay { .. }));
    assert!(matches!(text.unwrap(), DispatchOutcome::Replay { .. }));
    let starts = setup.port.starts.lock().unwrap();
    let events: Vec<_> = starts
        .iter()
        .map(|(bytes, _)| {
            serde_json::from_slice::<FrozenTurn>(bytes)
                .unwrap()
                .event_context
                .activity
                .event_id
        })
        .collect();
    assert_eq!(
        events,
        [setup.plan.identity.event_id.clone(), plan.identity.event_id]
    );
}

#[tokio::test]
async fn failed_plan_read_drops_the_reserved_admission_ticket() {
    let setup = Setup::new(supported()).await;
    let mut store = setup.server.store();
    setup.journal().order_admission(&mut store);
    let mut plans = Vec::new();
    for (id, media) in [("read-failure-media", true), ("read-failure-text", false)] {
        let mut activity = fixture::message(id);
        activity.event_id = cmaeg_core::ids::EventId::new(id).unwrap();
        if media {
            if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
                &mut activity.kind
            {
                attachments.push(super::builder_test_media::attachment());
            }
        }
        let request = fixture::request(fixture::targets, activity);
        let candidate = crate::ingress::routing_store::Candidate::prepare(
            &request,
            &fixture::routed(&request),
            id.as_bytes(),
            &fixture::keys(),
            fixture::NOW,
        )
        .unwrap();
        plans.push(store.admit(&candidate).await.unwrap());
    }
    let dispatcher = Dispatcher::new(
        store,
        setup.journal().clone(),
        setup.current.clone(),
        setup.port.clone(),
    );
    *setup.server.memory.unavailable_read_id.lock().unwrap() = Some(plans[0].admission_id.clone());
    assert!(matches!(
        dispatcher
            .dispatch(&plans[0].identity, &plans[0].targets[0].id, "media")
            .await,
        Err(ExecutionError::Unavailable)
    ));
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        dispatcher.dispatch(&plans[1].identity, &plans[1].targets[0].id, "text"),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(result, DispatchOutcome::Replay { .. }));
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn timed_out_media_releases_text_before_its_failure_notice_finishes() {
    use super::delivery_tests::{command, lane};
    use crate::delivery::{durable::receipt_for, intents::DeliveryOutcome};
    use std::time::Duration;
    let mut activity = fixture::message("expired media");
    if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } = &mut activity.kind {
        attachments.push(super::builder_test_media::attachment());
    }
    let setup =
        Setup::with_request(supported(), fixture::request(fixture::targets, activity)).await;
    let mut activity = fixture::message("later text");
    activity.event_id = cmaeg_core::ids::EventId::new("after-timeout").unwrap();
    let request = fixture::request(fixture::targets, activity);
    let candidate = crate::ingress::routing_store::Candidate::prepare(
        &request,
        &fixture::routed(&request),
        b"text",
        &fixture::keys(),
        fixture::NOW,
    )
    .unwrap()
    .with_received_at_ms(fixture::NOW * 1000 + 500)
    .unwrap();
    let text = setup.server.store().admit(&candidate).await.unwrap();
    let mut journal = setup
        .journal()
        .clone()
        .with_turn_timeout(Duration::from_millis(300));
    journal.clock_ms = Arc::new(|| fixture::NOW * 1000 + 500);
    let (delivery, mut replies) = lane(&setup);
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    )
    .with_readiness_acknowledgement(delivery.coordinator, "Working", false)
    .with_failure_text("Timed out");
    let (result, ()) = tokio::join!(
        dispatcher.dispatch(&setup.plan.identity, &setup.target().id, "media"),
        async {
            let notice = command(&mut replies).await;
            assert_eq!(notice.message.text.as_deref(), Some("Timed out"));
            let result = tokio::time::timeout(
                Duration::from_secs(1),
                dispatcher.dispatch(&text.identity, &text.targets[0].id, "text"),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(matches!(result, DispatchOutcome::Replay { .. }));
            assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
            notice
                .receipt
                .send(receipt_for(DeliveryOutcome::Confirmed {
                    platform_message_id: Some("timeout-notice".into()),
                }))
                .unwrap();
        }
    );
    assert!(matches!(result.unwrap(), DispatchOutcome::TimedOut));
}

#[tokio::test]
async fn uncertain_root_readback_preserves_admission_order() {
    for lost_response in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut store = setup.server.store();
        setup.journal().order_admission(&mut store);
        let mut plans = Vec::new();
        for (id, media) in [("readback-media", true), ("readback-text", false)] {
            let mut activity = fixture::message(id);
            activity.event_id = cmaeg_core::ids::EventId::new(id).unwrap();
            if media {
                if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
                    &mut activity.kind
                {
                    attachments.push(super::builder_test_media::attachment());
                }
            }
            let request = fixture::request(fixture::targets, activity);
            let candidate = crate::ingress::routing_store::Candidate::prepare(
                &request,
                &fixture::routed(&request),
                id.as_bytes(),
                &fixture::keys(),
                fixture::NOW,
            )
            .unwrap();
            if media && lost_response {
                setup
                    .server
                    .fault(candidate.admission_id().into(), true, false);
            }
            plans.push(store.admit(&candidate).await.unwrap());
        }
        assert_eq!(
            plans[0].targets[0].launch.event.conversation_id,
            plans[1].targets[0].launch.event.conversation_id
        );
        let dispatcher = Dispatcher::new(
            store,
            setup.journal().clone(),
            setup.current.clone(),
            setup.port.clone(),
        );
        // Dispatch the later event first: only admission's retained media ticket
        // can prevent it from starting while the media worker is still queued.
        let mut text =
            Box::pin(dispatcher.dispatch(&plans[1].identity, &plans[1].targets[0].id, "text"));
        tokio::select! {
            result = &mut text => panic!("later text bypassed admission order: {}", result.is_ok()),
            () = tokio::time::sleep(std::time::Duration::from_millis(100)) => {},
        }
        assert!(setup.port.starts.lock().unwrap().is_empty());
        let (media, text) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::join!(
                dispatcher.dispatch(&plans[0].identity, &plans[0].targets[0].id, "media"),
                text
            )
        })
        .await
        .unwrap();
        assert!(matches!(media.unwrap(), DispatchOutcome::Replay { .. }));
        assert!(matches!(text.unwrap(), DispatchOutcome::Replay { .. }));
        let starts = setup.port.starts.lock().unwrap();
        let events: Vec<_> = starts
            .iter()
            .map(|(bytes, _)| {
                serde_json::from_slice::<FrozenTurn>(bytes)
                    .unwrap()
                    .event_context
                    .activity
                    .event_id
            })
            .collect();
        assert_eq!(
            events,
            [
                plans[0].identity.event_id.clone(),
                plans[1].identity.event_id.clone()
            ],
            "lost root response: {lost_response}"
        );
    }
}
