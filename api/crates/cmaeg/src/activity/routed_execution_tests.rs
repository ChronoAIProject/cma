use super::*;
use crate::{
    delivery::{durable::DeliveryCoordinator, router::ShardedScheduler},
    providers::{parse_event, RecoveryEvent, SseFrame},
    turns::{
        execution_receipt::{
            ExecutionCommandBinding, ExecutionReceipt, ExecutionReceiptVerifier, ExecutionScope,
            ExecutionVerifiers,
        },
        routed::{
            test_support::{recovery_frame, supported, Setup},
            DispatchOutcome, Dispatcher, FrameDelivery, ReplayEffect, RoutedDelivery, StartResult,
        },
    },
};
use serde_json::{json, Value};
use std::{sync::atomic::Ordering, time::Duration};

const EXECUTOR_REFERENCE: &str = "nyxexec_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[path = "routed_execution_restart_tests.rs"]
mod restart;

struct SyntheticProvider(ExecutionScope);

impl ExecutionReceiptVerifier for SyntheticProvider {
    fn verify(&self, scope: &ExecutionScope, terminal: &Value) -> Option<ExecutionReceipt> {
        (scope == &self.0 && terminal["receipt"] == "fixture-terminal-handoff").then(|| {
            ExecutionReceipt {
                scope: self.0.clone(),
                reference: "executor-after-handoff".into(),
            }
        })
    }
}

fn terminal_frame(binding: &ExecutionCommandBinding, reference: &str) -> RecoveryEvent {
    let mut frame = recovery_frame("resp_1", 0, true);
    frame.raw["response"]["status"] = json!("completed");
    frame.raw["response"]["nyxbot_execution_receipt"] = json!({
        "command_binding": binding,
        "response_id": "resp_1",
        "executor_reference": reference
    });
    frame.event = parse_event(&SseFrame {
        event: None,
        id: Some("0".into()),
        data: frame.raw.to_string(),
        retry: None,
    })
    .unwrap();
    frame
}

#[tokio::test]
async fn routed_execution_receipt_repairs_exact_replay_and_survives_restart_in_get_and_sse() {
    routed_execution_receipt(true, false, false).await;
}

#[tokio::test]
async fn routed_execution_receipt_persists_on_initial_terminal_delivery() {
    routed_execution_receipt(true, true, false).await;
}

#[tokio::test]
async fn routed_execution_receipt_for_legacy_command_stays_unknown_after_exact_replay() {
    routed_execution_receipt(false, true, false).await;
}

#[tokio::test]
async fn routed_execution_receipt_for_another_command_leaves_delivery_settled() {
    routed_execution_receipt(true, true, true).await;
}

async fn routed_execution_receipt(
    bound_at_dispatch: bool,
    initially_enabled: bool,
    cross_command: bool,
) {
    let mut event = fixture::message("synthetic Lark message");
    event.source = cmaeg_core::activity::SourceKind::NyxidRelay {
        platform: cmaeg_core::channel::Platform::Lark,
        route_id: fixture::ROUTE.into(),
    };
    let (server, mut state, mut request, mut creator) = fixture_app_for(
        |value| value["routing"]["default_targets"] = json!([fixture::NYX]),
        event,
    )
    .await;
    let channel_id = request.channel.id.clone();
    fixture::rewrite_ref(&mut request, |event| event.channel_id = channel_id);
    let _authorization = live_auth(&mut state, &mut creator).await;
    let mut setup = Setup::with_request(supported(), request.clone()).await;
    let dispatcher = |setup: &Setup, enabled| {
        Dispatcher::new(
            setup.server.store(),
            setup
                .journal()
                .clone()
                .with_execution_verifiers(Arc::new(ExecutionVerifiers::configured(enabled))),
            setup.current.clone(),
            setup.port.clone(),
        )
    };
    setup.dispatcher = dispatcher(&setup, bound_at_dispatch);
    // Lose the first response before acceptance is known. A fresh dispatcher
    // must submit the saved body even if the local switch changed.
    *setup.port.next.lock().unwrap() = Some(StartResult::Unknown);
    assert!(matches!(
        setup.dispatch().await.unwrap(),
        DispatchOutcome::Retry(delay) if delay == Duration::from_secs(5)
    ));
    setup.dispatcher = dispatcher(&setup, !bound_at_dispatch);
    assert!(matches!(
        setup.dispatch().await.unwrap(),
        DispatchOutcome::Retry(delay) if delay == Duration::from_secs(5)
    ));
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    let plan = &setup.plan;
    let identity = &plan.identity;
    let target = setup.target();
    assert_eq!(target.launch.provider.slug.as_str(), "nyxbot");
    let consumer = target.launch.consumer.as_str();
    let cold_store = || {
        Arc::new(
            ActivityStore::new(server.records.clone(), Arc::new(fixture::keys()))
                .with_execution_attribution(true),
        )
    };
    let activity = cold_store();
    activity.received(&request).await.unwrap();
    let mut accepted = Change::state(consumer, ConsumerState::Accepted, Some("resp_1".into()));
    accepted.provider = Some(target.launch.provider.slug.to_string());
    accepted.agent_id = Some("native-provider-agent".into());
    activity
        .change(
            identity.record_id.as_str(),
            identity.event_id.as_str(),
            &accepted,
        )
        .await
        .unwrap();
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let DispatchOutcome::Replay {
        mut lease,
        body,
        response_id,
        ..
    } = setup.dispatch().await.unwrap()
    else {
        panic!("routed response must be accepted");
    };
    assert_eq!(response_id, "resp_1");
    let mut binding = ExecutionCommandBinding::for_target(plan, target);
    let wire: Value = serde_json::from_slice(&body.provider_body()).unwrap();
    if bound_at_dispatch {
        assert_eq!(wire["execution_binding"], json!(binding));
    } else {
        assert!(wire.get("execution_binding").is_none());
    }
    {
        let starts = setup.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 2);
        assert!(starts[0].0 == starts[1].0, "retry changed frozen bytes");
        let frozen: Value = serde_json::from_slice(&starts[0].0).unwrap();
        assert_eq!(
            frozen["idempotency_key"],
            target.launch.idempotency_key.as_str()
        );
    }
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
    let (delivery, mut sends) = tokio::sync::mpsc::channel(1);
    let lane = |verifiers| {
        RoutedDelivery::new(
            setup.server.store(),
            setup
                .journal()
                .clone()
                .with_activity(cold_store())
                .with_execution_verifiers(Arc::new(verifiers)),
            setup.current.clone(),
            DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(delivery.clone()))),
        )
    };
    if cross_command {
        binding.command_id = "other-fixture-command".into();
    }
    let receipt = terminal_frame(&binding, EXECUTOR_REFERENCE);
    let expects_attribution = bound_at_dispatch && !cross_command;
    let initial = lane(ExecutionVerifiers::configured(initially_enabled));
    assert!(matches!(
        initial
            .deliver_frame(
                identity,
                &target.id,
                &mut lease,
                &receipt,
                ReplayEffect::NoEffect
            )
            .await
            .unwrap(),
        FrameDelivery::Settled { cursor: 0, .. }
    ));

    let current = || activity.latest(&identity.owner, identity.record_id.as_str());
    let before = crate::activity::public_page(&current().await.unwrap());
    let previous = &before.items[0].consumers[0];
    assert_eq!(previous.state, ConsumerState::Completed);
    assert_eq!(
        previous.execution_reference.as_deref(),
        (expects_attribution && initially_enabled).then_some(EXECUTOR_REFERENCE),
    );
    let on = lane(ExecutionVerifiers::configured(true));
    assert!(on
        .deliver_frame(
            identity,
            &target.id,
            &mut lease,
            &terminal_frame(&binding, "nyxexec_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            ReplayEffect::NoEffect
        )
        .await
        .is_err());
    assert_eq!(current().await.unwrap().cursor, before.cursor);
    assert!(matches!(
        on.deliver_frame(
            identity,
            &target.id,
            &mut lease,
            &receipt,
            ReplayEffect::NoEffect
        )
        .await
        .unwrap(),
        FrameDelivery::Settled { cursor: 0, .. }
    ));
    assert!(sends.try_recv().is_err());

    state.activity = cold_store();
    let page = read_visible_activity(state, creator, request.channel.id.to_string()).await;
    let consumer = &page["items"][0]["consumers"][0];
    assert_eq!(
        consumer["execution_reference"].as_str(),
        expects_attribution.then_some(EXECUTOR_REFERENCE)
    );
    assert_eq!(consumer["agent_id"], "native-provider-agent");
    assert_eq!(consumer["response_id"], "resp_1");
}

async fn read_visible_activity(state: ManagementState, creator: Creator, raw: String) -> Value {
    let response =
        crate::http::activity::latest(State(state.clone()), creator.clone(), Path(raw.clone()))
            .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1_000_000)
        .await
        .unwrap();
    let page: Value = serde_json::from_slice(&body).unwrap();
    let response = crate::http::activity::stream(
        State(state),
        creator,
        Path(raw),
        Query(crate::http::activity::ActivityQuery {
            cursor: Some(page["cursor"].as_str().unwrap().into()),
        }),
        auth_headers(),
    )
    .await;
    let mut stream = response.into_body().into_data_stream();
    let frame = tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let data = std::str::from_utf8(&frame)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(data).unwrap(), page);
    page
}
