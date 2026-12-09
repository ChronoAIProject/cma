use super::{fake_provider::FakeProviderConfig, support::Fixture};
use cmaeg::ingress::launch::{LaunchOutcome, TurnLauncher};
use std::sync::{Arc, Mutex};
use tracing::instrument::WithSubscriber;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn documented_refusals_settle_and_unproved_refusals_remain_unknown_without_retrying() {
    for (status, code, phase) in [
        (410, "partition_agent_missing", "refused"),
        (409, "partition_agent_unavailable", "refused"),
        (403, "verified_sender_context_invalid", "refused"),
        (422, "verified_sender_context_unsupported", "refused"),
        (409, "agent_command_admission_conflict", "unknown"),
        (403, "private-provider-value", "unknown"),
        (404, "response_not_found", "unknown"),
    ] {
        let fixture = Fixture::new(
            FakeProviderConfig {
                response_refusal: Some((status, code.into())),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        assert!(matches!(
            fixture
                .runner
                .launch(fixture.request("refused-event"))
                .await,
            LaunchOutcome::Admitted { .. }
        ));
        let state = fixture.cma.routed_phase(&fixture.keys, phase).await;
        if phase == "refused" {
            assert_eq!(state["phase"]["code"], code);
        }
        assert!(!state.to_string().contains("private-provider-value"));
        assert!(!state.to_string().contains("private provider diagnostic"));
        assert_eq!(
            fixture
                .fake
                .requests()
                .iter()
                .filter(|c| c.method == "POST")
                .count(),
            1
        );
        assert!(fixture.fake.admitted().is_empty());
        fixture.runner.stop();
        fixture.runner.stopped().await;
    }
}

#[tokio::test]
async fn failed_starts_keep_private_provider_diagnostics_out_of_logs_and_records() {
    let logs = Logs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    async {
        let fixture = Fixture::new(
            FakeProviderConfig {
                response_refusal: Some((403, "guest_denied".into())),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        let request = fixture.request("refused-event");
        let reference = request.event_ref.as_str().to_owned();
        let channel = request.channel.id.to_string();
        assert!(matches!(
            fixture.runner.launch(request).await,
            LaunchOutcome::Admitted { .. }
        ));
        let state = fixture.cma.routed_phase(&fixture.keys, "unknown").await;
        fixture.runner.stop();
        fixture.runner.stopped().await;
        let captured = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        for forbidden in [
            reference.as_str(),
            channel.as_str(),
            "runtime-test-provider-bearer",
            "private provider diagnostic",
            "guest_denied",
        ] {
            assert!(!captured.contains(forbidden), "{captured}");
            assert!(!state.to_string().contains(forbidden));
        }
        assert_eq!(
            fixture
                .fake
                .requests()
                .iter()
                .map(|c| c.method.as_str())
                .collect::<Vec<_>>(),
            ["PUT", "POST"]
        );
    }
    .with_subscriber(subscriber)
    .await;
}
