use super::{direct_activity_contract, recording_admission::Recording};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg::{
    channels::resolver::ChannelResolver,
    http::admission::{Admission, Durable},
    ingress::{
        launch::{LaunchOutcome, LaunchRequest, TurnLauncher},
        routing_store::MAX_SOURCE_BYTES,
        IngressState,
    },
    records::RecordClient,
};
use cmaeg_core::{activity::SourceKind, seal::MasterKeyRing};
use futures_util::future::BoxFuture;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[derive(Default)]
struct Recorder(AtomicUsize);
impl TurnLauncher for Recorder {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'_, LaunchOutcome> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            LaunchOutcome::Accepted {
                response_id: "recorded-response".into(),
            }
        })
    }
}

fn fixture() -> (IngressState, LaunchRequest, Arc<Recorder>) {
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([1; 32]))).unwrap());
    let records = RecordClient::new("http://127.0.0.1:9", "synthetic-service").unwrap();
    let request = direct_activity_contract::request(&keys, &records);
    let recorder = Arc::new(Recorder::default());
    let state = IngressState::new(
        ChannelResolver::new(Arc::new(records), keys.clone(), Default::default()),
        keys,
        Default::default(),
        recorder.clone(),
    )
    .unwrap();
    (state, request, recorder)
}

#[tokio::test]
async fn production_admission_never_calls_a_recording_launcher_without_routed_state() {
    let (state, request, recorder) = fixture();
    let source = Durable::capture(&state, &request, b"verified", true);
    assert!(source.is_none());
    let hold = state.inflight.clone().try_acquire_owned().unwrap();
    let (outcome, hold) = Durable::launch(&state, request, source, hold).await;
    assert!(matches!(outcome, LaunchOutcome::Refused(problem)
        if problem.status == 503 && problem.detail.as_deref() == Some("routed_admission_unavailable")));
    assert_eq!(recorder.0.load(Ordering::SeqCst), 0);
    drop(hold);
    assert_eq!(
        state.inflight.available_permits(),
        state.config.max_inflight
    );
}

#[tokio::test]
async fn explicit_recording_admission_preserves_capacity_and_requires_verified_bounded_input() {
    let (state, request, recorder) = fixture();
    for (body, status) in [(None, 503), (Some(vec![0; MAX_SOURCE_BYTES + 1]), 413)] {
        let source = body
            .as_ref()
            .and_then(|body| Recording::capture(&state, &request, body, true));
        let hold = state.inflight.clone().try_acquire_owned().unwrap();
        let (outcome, hold) = Recording::launch(&state, request.clone(), source, hold).await;
        assert!(matches!(outcome, LaunchOutcome::Refused(problem) if problem.status == status));
        drop(hold);
    }
    assert_eq!(recorder.0.load(Ordering::SeqCst), 0);
    let source = Recording::capture(&state, &request, b"verified", true);
    let hold = state.inflight.clone().try_acquire_owned().unwrap();
    let (outcome, hold) = Recording::launch(&state, request, source, hold).await;
    assert!(matches!(outcome, LaunchOutcome::Accepted { .. }));
    assert_eq!(recorder.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        state.inflight.available_permits(),
        state.config.max_inflight - 1
    );
    drop(hold);
    assert_eq!(
        state.inflight.available_permits(),
        state.config.max_inflight
    );
}

#[tokio::test]
async fn recording_http_admission_cannot_bypass_the_native_discord_inbox() {
    let (state, mut request, recorder) = fixture();
    let captured = Recording::capture(&state, &request, b"verified", true);
    request.activity.source = SourceKind::Discord {
        bot_id: "111111111111111111".into(),
    };
    assert!(Recording::capture(&state, &request, b"verified", true).is_none());
    let hold = state.inflight.clone().try_acquire_owned().unwrap();
    let (outcome, _) = Recording::launch(&state, request, captured, hold).await;
    assert!(matches!(outcome, LaunchOutcome::Refused(problem)
        if problem.status == 400 && problem.detail.as_deref() == Some("native_discord_verified_inbox_required")));
    assert_eq!(recorder.0.load(Ordering::SeqCst), 0);
}
