use super::*;
use crate::{
    channels::resolver::ChannelResolver,
    ingress::{launch::TurnLauncher, routing_plan::fixture},
    records::RecordClient,
    turns::routed::scheduler::{Disposition, ScheduleConfig, Scheduler, TargetExecutor, WorkItem},
};
use cmaeg_core::activity::{InteractionResult, SourceKind};
use futures_util::future::BoxFuture;
use std::sync::Mutex;

#[derive(Default)]
struct Recorder(Mutex<Vec<LaunchRequest>>);
impl TurnLauncher for Recorder {
    fn launch(&self, request: LaunchRequest) -> BoxFuture<'_, LaunchOutcome> {
        self.0.lock().unwrap().push(request);
        Box::pin(async {
            LaunchOutcome::Accepted {
                response_id: "fixture-response".into(),
            }
        })
    }
}

struct NoExecution;
impl TargetExecutor for NoExecution {
    fn execute<'a>(&'a self, _: &'a WorkItem) -> BoxFuture<'a, Disposition> {
        panic!("admission boundary tests must not execute a turn")
    }
}

fn state() -> (IngressState, Arc<Recorder>, Scheduler) {
    let keys = Arc::new(fixture::keys());
    let records = RecordClient::new("https://manager.example", "boundary-fixture").unwrap();
    let plans = PlanStore::new(records.clone(), keys.clone());
    let (scheduler, handle) = Scheduler::new(
        Arc::new(plans.clone()),
        Arc::new(NoExecution),
        ScheduleConfig::default(),
    )
    .unwrap();
    let routed = RoutedIngress::new(
        plans,
        handle,
        keys.clone(),
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
    );
    let recorder = Arc::new(Recorder::default());
    let state = IngressState::new(
        ChannelResolver::new(Arc::new(records), keys.clone(), Default::default()),
        keys,
        Default::default(),
        recorder.clone(),
    )
    .unwrap()
    .with_routed(Some(Arc::new(routed)));
    (state, recorder, scheduler)
}

fn discord_requests() -> [LaunchRequest; 2] {
    let mut activity = fixture::message("native Discord message");
    activity.source = SourceKind::Discord {
        bot_id: "111111111111111111".into(),
    };
    let message = fixture::request(|_| {}, activity.clone());
    activity.kind = ActivityKind::Interaction(InteractionResult {
        block_id: "fixture-block".into(),
        action_id: "fixture-action".into(),
        values: Default::default(),
    });
    [message, fixture::request(|_| {}, activity)]
}

#[tokio::test]
async fn http_capture_excludes_native_discord_messages_and_components() {
    let (state, recorder, _scheduler) = state();
    for request in discord_requests() {
        assert!(state
            .capture_routed(&request, b"HTTP bytes", true)
            .is_none());
    }
    assert!(recorder.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn http_admission_rejects_native_discord_even_with_captured_bytes() {
    let (state, recorder, _scheduler) = state();
    // A caller can retain bytes captured for another source; admission must
    // enforce the native inbox boundary independently of capture.
    let other = fixture::request(|_| {}, fixture::message("HTTP message"));
    let captured = state.capture_routed(&other, b"HTTP bytes", true).unwrap();
    for state in [
        state.clone(),
        state.clone().with_routed(None),
        state.with_routed(None).with_test_routed_admission(),
    ] {
        let state = state.with_profile_revisions(true);
        for request in discord_requests() {
            assert!(state
                .capture_routed(&request, b"HTTP bytes", true)
                .is_none());
            for source in [None, Some(captured.clone())] {
                let permit = state.inflight.clone().try_acquire_owned().unwrap();
                let (outcome, permit) = state
                    .launch_verified_with_remaining_permit(request.clone(), source, permit)
                    .await;
                assert!(matches!(outcome, LaunchOutcome::Refused(Problem {
                    code: ProblemCode::InvalidRequest, status: 400, detail: Some(detail), ..
                }) if detail == "native_discord_verified_inbox_required"));
                assert!(permit.is_some());
                drop(permit);
                assert_eq!(
                    state.inflight.available_permits(),
                    state.config.max_inflight
                );
            }
        }
    }
    assert!(recorder.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_admission_delivers_the_verified_request_to_the_recorder() {
    let (state, recorder, _scheduler) = state();
    let state = state.with_routed(None).with_test_routed_admission();
    for activity in [fixture::message("verified message"), fixture::custom(None)] {
        let request = fixture::request(
            |value| {
                value["routing"] = serde_json::Value::Null;
                value["secrets"]["consumer_keys"] = serde_json::json!([]);
            },
            activity,
        );
        let captured = state.capture_routed(&request, b"verified bytes", true);
        assert!(captured.is_some());
        let permit = state.inflight.clone().try_acquire_owned().unwrap();
        let outcome = state
            .launch_verified(request.clone(), captured, permit)
            .await;
        assert!(matches!(outcome, LaunchOutcome::Accepted { response_id }
            if response_id == "fixture-response"));
        let requests = recorder.0.lock().unwrap();
        let recorded = requests.last().unwrap();
        assert!(Arc::ptr_eq(&recorded.channel, &request.channel));
        assert_eq!(recorded.activity, request.activity);
        assert_eq!(recorded.conversation_id, request.conversation_id);
        assert_eq!(recorded.idempotency_key, request.idempotency_key);
        assert_eq!(recorded.consumer, request.consumer);
        assert_eq!(recorded.received_at, request.received_at);
        assert_eq!(
            serde_json::to_value(&recorded.event_ref).unwrap(),
            serde_json::to_value(&request.event_ref).unwrap()
        );
        assert_eq!(
            state.inflight.available_permits(),
            state.config.max_inflight
        );
    }
    assert_eq!(recorder.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn test_admission_requires_bounded_captured_bytes() {
    let (state, recorder, _scheduler) = state();
    let state = state.with_routed(None).with_test_routed_admission();
    let request = fixture::request(|_| {}, fixture::message("verified message"));
    let oversized = state.capture_routed(&request, &vec![0; MAX_SOURCE_BYTES + 1], true);
    for (source, status, detail) in [
        (None, 503, "verified_ingress_bytes_unavailable"),
        (oversized, 413, "routed_event_too_large"),
    ] {
        let permit = state.inflight.clone().try_acquire_owned().unwrap();
        let outcome = state.launch_verified(request.clone(), source, permit).await;
        assert!(matches!(outcome, LaunchOutcome::Refused(problem)
            if problem.status == status && problem.detail.as_deref() == Some(detail)));
        assert_eq!(
            state.inflight.available_permits(),
            state.config.max_inflight
        );
    }
    assert!(recorder.0.lock().unwrap().is_empty());
}
