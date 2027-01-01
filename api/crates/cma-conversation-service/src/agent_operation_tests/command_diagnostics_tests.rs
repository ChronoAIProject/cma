use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use std::io::Write;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);
impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn interrupt_measurements_accumulate_only_completed_stages_before_one_report() {
    use layer2_core::sandbox::agent_io::InterruptBindReject;
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let claim = CommandClaim {
        agent_id: layer2_core::AgentId("agt_fixture".into()),
        command_id: layer2_core::ids::AgentCommandId("cmd_fixture".into()),
        holder: "private-worker".into(),
        fence: 1,
    };
    let mut timing = InterruptTiming::new(Some(&claim));
    timing.set_queue_deadline(Some("2000-01-01T00:00:00Z"));
    for result in [Err("private-conflict"), Ok(())] {
        timing
            .lookup(tokio::time::advance(Duration::from_millis(7)))
            .await;
        let attempted = timing
            .bind(async {
                let id = claim.command_id.as_str();
                assert_eq!(InterruptBindReject::first(id), None);
                if InterruptBindReject::QueueExpired.when(result.is_err()) {
                    let (reason, remaining) = InterruptBindReject::first(id).unwrap();
                    assert_eq!(reason, InterruptBindReject::QueueExpired);
                    assert!(remaining < 0);
                } else {
                    assert_eq!(InterruptBindReject::first(id), None);
                }
                tokio::time::advance(Duration::from_millis(2)).await;
                result
            })
            .await;
        assert_eq!(attempted, result);
        assert!(logs.0.lock().unwrap().is_empty());
    }
    drop(timing);
    drop(InterruptTiming::new(None));
    let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(!output.contains("private"));
    let report: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(report["fields"]["runtime_lookup_us"], 14000);
    assert_eq!(report["fields"]["dispatch_bind_us"], 4000);
    assert_eq!(report["fields"]["bind_attempts"], 2);
    assert_eq!(report["fields"]["bound"], true);
}

#[tokio::test]
async fn only_unbound_claimed_interrupts_report_at_warning_level() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::WARN)
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let claim = CommandClaim {
        agent_id: layer2_core::AgentId("agt_fixture".into()),
        command_id: layer2_core::ids::AgentCommandId("cmd_fixture".into()),
        holder: "private-worker".into(),
        fence: 1,
    };
    for result in [Ok(()), Err("private-conflict")] {
        let mut timing = InterruptTiming::new(Some(&claim));
        assert_eq!(timing.bind(async { result }).await, result);
        assert!(logs.0.lock().unwrap().is_empty());
    }
    drop(InterruptTiming::new(None));
    let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(!output.contains("private"));
    let report: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(report["level"], "WARN");
    assert_eq!(report["fields"]["command_id"], "cmd_fixture");
    assert_eq!(report["fields"]["bind_attempts"], 1);
    assert_eq!(report["fields"]["bound"], false);
}

#[tokio::test]
async fn claimed_interrupt_logs_once_after_cancel_without_ambient_input() {
    use super::super::ledger_tests::reservation;
    use layer3_adapter::ConversationInput;

    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    operations
        .send_message(&owner(), &agent.id, "private-message".into())
        .await
        .unwrap();
    let active = store.get_agent(&agent.id).await.unwrap().unwrap();
    let mut stop = reservation(&active, &parent, "stop");
    stop.response_id = None;
    stop.envelope.command = AgentCommand::Interrupt;
    stop.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    stop.admitted_at = layer2_core::now_rfc3339();
    stop.queue_deadline = "9999-12-31T23:59:59Z".into();
    store.reserve_command(stop).await.unwrap();
    let claimed = store
        .claim_next_command(request(&active, "worker", &layer2_core::now_rfc3339()))
        .await
        .unwrap()
        .unwrap();
    inputs.lock().unwrap().clear();

    let logs = Logs::default();
    let writer = logs.clone();
    let delivered = inputs.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || {
            assert!(matches!(
                delivered.lock().unwrap().as_slice(),
                [ConversationInput::Cancel]
            ));
            writer.clone()
        })
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let _span = tracing::info_span!("request", input = "private-span").entered();
    operations
        .execute_claimed_command(&owner(), &claimed)
        .await
        .unwrap();
    let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert_eq!(output.lines().count(), 1);
    assert!(output.contains("interrupt_timing"));
    assert!(output.contains(claimed.receipt.envelope.command_id.as_str()));
    assert!(output.contains("runtime_lookup_us="));
    assert!(output.contains("dispatch_bind_us="));
    assert!(output.contains("bind_attempts=1"));
    assert!(output.contains("bound=true"));
    assert!(!output.contains("private"));
}

#[tokio::test(start_paused = true)]
async fn interrupt_timing_records_post_commit_delays_and_cancellation_once() {
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let claim = CommandClaim {
        agent_id: layer2_core::AgentId("agt_fixture".into()),
        command_id: layer2_core::ids::AgentCommandId("cmd_fixture".into()),
        holder: "private-worker".into(),
        fence: 1,
    };
    for (send, settle, result) in [
        (1, Some(1), Some(true)),
        (71, Some(29), Some(true)),
        (3, Some(4), Some(false)),
        (5, None, None),
        (6, Some(7), None),
    ] {
        let mut timing = InterruptTiming::new(Some(&claim));
        timing.bind(async { Ok::<_, ()>(()) }).await.unwrap();
        timing.start_send();
        tokio::time::advance(Duration::from_millis(send)).await;
        if let Some(ms) = settle {
            timing.start_settlement();
            tokio::time::advance(Duration::from_millis(ms)).await;
        }
        if let Some(ok) = result {
            timing.finish(ok);
        }
    }
    let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(!output.contains("private"));
    let times: Vec<_> = output
        .lines()
        .map(|line| {
            let report: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(report["level"], "WARN");
            let fields = &report["fields"];
            assert_eq!(fields["bound"], true);
            (
                fields["guarded_send_us"].as_u64().unwrap(),
                fields["settle_us"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        times,
        [(71000, 29000), (3000, 4000), (5000, 0), (6000, 7000)]
    );
}

#[tokio::test]
async fn preparation_diagnostics_are_bounded_and_never_format_private_errors_or_commands() {
    let (store, agent, parent) = fixture(AgentStatus::Paused).await;
    let command = reserve_command_fixture(
        &store,
        &agent,
        &parent,
        "diagnostics",
        AgentCommand::message("private-input-marker"),
    )
    .await;
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let result = observe_command_preparation(
        &command,
        "prerequisite",
        async { Err::<(), _>("private-upstream-marker") },
        |_| "unavailable",
    )
    .await;
    assert_eq!(result, Err("private-upstream-marker"));
    let result = tokio::time::timeout(
        Duration::from_millis(1),
        observe_command_preparation(
            &command,
            "scheduling",
            std::future::pending::<Result<(), ()>>(),
            |_| "unused",
        ),
    )
    .await;
    assert!(result.is_err());
    observe_command_preparation(
        &command,
        "success_boundary",
        async { Ok::<_, ()>(()) },
        |_| "unused",
    )
    .await
    .unwrap();
    let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert_eq!(output.lines().count(), 2);
    for expected in [
        command.receipt.envelope.command_id.as_str(),
        agent.id.as_str(),
        "prerequisite",
        "unavailable",
        "scheduling",
        "cancelled",
    ] {
        assert!(output.contains(expected), "missing {expected}");
    }
    for private in [
        "private-input-marker",
        "private-upstream-marker",
        "success_boundary",
    ] {
        assert!(!output.contains(private));
    }
}

#[tokio::test]
async fn prerequisite_refusals_log_precise_causes_but_record_only_legacy_codes() {
    for (code, cause) in [
        (
            CommandFailureCode::CredentialSetupRequired,
            "CredentialSetupRequired",
        ),
        (
            CommandFailureCode::ConnectionsRequired,
            "ConnectionsRequired",
        ),
    ] {
        let (store, agent, parent) = fixture(AgentStatus::Paused).await;
        let mut command = reserve_command_fixture(
            &store,
            &agent,
            &parent,
            "refusal",
            AgentCommand::message("private-input-marker"),
        )
        .await;
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(logs.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        command
            .reject_unclaimed(command.revision, code, layer2_core::now_rfc3339())
            .unwrap();
        let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert_eq!(output.lines().count(), 1);
        assert!(output.contains("event=\"command_refusal\""));
        assert!(output.contains(&format!("error_kind={cause}")));
        assert!(output.contains(command.receipt.envelope.command_id.as_str()));
        assert!(!output.contains("private-input-marker"));
        assert_eq!(
            serde_json::to_value(&command).unwrap()["work"]["failure"]["code"],
            "execution_failed"
        );
        assert_eq!(command.status, AgentResponseStatus::Failed);
        assert!(command.work.dispatch.is_none());
    }
}
