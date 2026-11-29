use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::hosted::{acp::ingress::fixture::fixture, retained_json::JsonFrame};
use crate::PromptIdentity;

const REFUSAL: &str = r#"unexpected status 402 Payment Required: {"error":"insufficient_credits","error_code":11300,"message":"PRIVATE_BODY_SENTINEL","payer":"PRIVATE_PAYER_SENTINEL","wallet":"PRIVATE_WALLET_SENTINEL"} https://private.invalid X-Private-Header"#;

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn trace_terminal(admitted: bool, value: Value) -> String {
    trace_terminal_at(tracing::Level::INFO, admitted, value)
}

fn trace_terminal_at(level: tracing::Level, admitted: bool, value: Value) -> String {
    let mut fixture = fixture();
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(level)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let terminal = if admitted {
            fixture.bridge.prepare_terminal(&value).unwrap()
        } else {
            fixture.bridge.ingress = None;
            fixture.bridge.json_pools = None;
            None
        };
        assert!(output.lock().unwrap().is_empty());
        let frame = JsonFrame::legacy(value).with_prepared_terminal(terminal);
        fixture.bridge.terminal_update(&frame).unwrap();
    });
    let bytes = std::mem::take(&mut *output.lock().unwrap());
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn terminal_observation_labels_acp_receive_and_cancel_write_boundaries() {
    use crate::terminal_observation::{active, enable};
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .finish();
    assert!(tracing::subscriber::with_default(subscriber, active).is_none());
    enable("fixture");
    for admitted in [false, true] {
        let prompt = PromptIdentity::new("synthetic conversation", 1, u64::from(admitted) + 1);
        let output = trace_terminal_at(
            tracing::Level::DEBUG,
            admitted,
            json!({"id": prompt.as_str(), "result": {"stopReason": "end_turn"}}),
        );
        assert!(
            output.contains("stage=\"acp_terminal_received\""),
            "{output}"
        );
        assert!(output.contains("boundary=\"acp_receive\""), "{output}");
        assert!(!output.contains("native_terminal"), "{output}");
        assert!(!output.contains(prompt.as_str()), "{output}");
    }
    trace_cancel_write().await;
}

async fn trace_cancel_write() {
    use crate::hosted::update_relay::UpdateRelay;
    use crate::terminal_observation::Correlation;

    let fixture = fixture();
    let session = "synthetic-cancel-session";
    fixture.activate_as(session).await;
    let prompt = PromptIdentity::new(session, 1, 42);
    fixture.bridge.remember_prompt(prompt.clone()).await;
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || LogWriter(sink.clone()))
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let (updates, receiver) = UpdateRelay::capture_admitted(&fixture.policy).unwrap();
    fixture
        .bridge
        .drive(crate::ConversationInput::Cancel, &updates)
        .await
        .unwrap();
    assert!(receiver.take().unwrap().is_none());
    assert_eq!(fixture.writes.lock().unwrap().len(), 1);
    let logs = String::from_utf8(std::mem::take(&mut *output.lock().unwrap())).unwrap();
    assert!(logs.contains("stage=\"cancel_control_write_result\""));
    assert!(logs.contains("boundary=\"acp_write\""));
    assert!(logs.contains("result=\"ok\""));
    assert!(logs.contains(&Correlation::prompt(prompt.as_str()).to_string()));
    assert!(logs.contains(&Correlation::cancel_session(session).to_string()));
    assert!(!logs.contains(prompt.as_str()));
    assert!(!logs.contains(session));
}

#[test]
fn credit_refusal_emits_safe_fields_for_both_terminal_decode_paths() {
    let prompt = PromptIdentity::new("PRIVATE_CONVERSATION_SENTINEL", 2, 7);
    for admitted in [false, true] {
        for id in [prompt.as_str(), "PRIVATE_UNSCOPED_ID"] {
            let log = trace_terminal(admitted, json!({"id": id, "error": {"message": REFUSAL}}));
            assert_eq!(log.lines().count(), 1, "{log}");
            for field in [
                "model_gateway_credit_refusal",
                "managed_model_gateway",
                "http_status=402",
                "provider_error_code=11300",
                "failure_class=\"insufficient_credits\"",
                "agent_correlation_digest=\"fixture\"",
            ] {
                assert!(log.contains(field), "{log}");
            }
            let expected = if id == prompt.as_str() {
                id
            } else {
                "unavailable"
            };
            assert!(
                log.contains(&format!("prompt_id_hash=\"{expected}\"")),
                "{log}"
            );
            for private in ["PRIVATE_", "https://", "X-Private-Header"] {
                assert!(!log.contains(private), "{log}");
            }
            if admitted && id == prompt.as_str() {
                print!("{log}");
            }
        }
    }
}

#[test]
fn credit_diagnostic_ignores_unconfirmed_refusals_and_recovered_warnings() {
    for admitted in [false, true] {
        for diagnostic in [
            REFUSAL.replace("402 Payment Required", "403 Forbidden"),
            REFUSAL.replace("11300", "11301"),
            REFUSAL.replace("insufficient_credits", "other_error"),
            "unexpected status 402 Payment Required: {".into(),
        ] {
            let log = trace_terminal(
                admitted,
                json!({"id": "rpc", "error": {"message": diagnostic}}),
            );
            assert!(log.is_empty(), "{log}");
        }
        let log = trace_terminal(
            admitted,
            json!({"id": "rpc", "result": {"stopReason": "end_turn",
                "_meta": {"jetbrains": {"air": {"sessionFailure": {
                    "severity": "warning", "title": REFUSAL
                }}}}
            }}),
        );
        assert!(log.is_empty(), "{log}");
    }
}
