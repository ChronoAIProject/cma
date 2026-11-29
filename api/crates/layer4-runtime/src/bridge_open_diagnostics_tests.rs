use super::*;
use std::io::{self, Write};

const OPEN: &[u8] = br#"{"jsonrpc":"2.0","id":3,"method":"session/new"}"#;
const SECOND_OPEN: &[u8] = br#"{"jsonrpc":"2.0","id":4,"method":"session/new"}"#;
const SUCCESS: &[u8] = br#"{"jsonrpc":"2.0","id":3,"result":{"sessionId":"sample"}}"#;
const FAILURE: &[u8] =
    br#"{"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"private fixture message"}}"#;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    fn install(&self) -> tracing::subscriber::DefaultGuard {
        let log = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(move || log.clone())
                .finish(),
        )
    }
}

#[tokio::test(start_paused = true)]
async fn rejection_logs_one_bounded_redacted_tail_even_if_stderr_arrives_after_stdout() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("private-fixture-agent"));
    diagnostics.stderr(b"ENOENT unrelated prelude\n");
    diagnostics.input(OPEN);
    diagnostics.stderr(b"EACCES earlier line\n");
    for _ in 0..MAX_TAIL {
        diagnostics.stderr(b"private filler\n");
    }
    diagnostics.stderr(&vec![b'x'; MAX_LINE]);
    diagnostics.stderr(b" ENOSPC\n");
    diagnostics.stderr(b"Type");
    diagnostics.output(FAILURE);
    diagnostics.stderr(b"Error: /private/home and private provider detail\n");
    diagnostics.stderr(b"ECONNRESET trailing fragment");
    assert!(log.text().is_empty());
    tokio::time::sleep(STDERR_DRAIN_WINDOW + Duration::from_millis(1)).await;
    diagnostics.output(FAILURE);

    let text = log.text();
    assert_eq!(text.matches("ACP session/new rejected").count(), 1);
    assert_eq!(text.matches(r#""line_redacted""#).count(), MAX_TAIL - 3);
    assert!(text.contains("rpc_id=3"));
    assert!(text.contains("rpc_error=-32603"));
    assert!(text.contains(&diagnostics.agent_sha256));
    assert!(text.contains(r#""oversized_line_redacted", "TypeError", "ECONNRESET""#));
    for excluded in ["private", "ENOENT", "EACCES", "ENOSPC"] {
        assert!(!text.contains(excluded), "{text}");
    }
}

#[tokio::test(start_paused = true)]
async fn mismatch_success_and_expiry_emit_no_warning() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("agent"));
    diagnostics.input(OPEN);
    diagnostics.stderr(b"EACCES\n");
    diagnostics.output(br#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603}}"#);
    diagnostics.output(br#"{"jsonrpc":"2.0","id":3,"method":"session/request_permission","error":{"code":-32603}}"#);
    assert_eq!(
        diagnostics
            .state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .id,
        3
    );
    diagnostics.output(SUCCESS);
    diagnostics.output(FAILURE);
    assert!(diagnostics.state.lock().unwrap().pending.is_none());

    diagnostics.input(OPEN);
    tokio::time::advance(CAPTURE_WINDOW).await;
    diagnostics.output(FAILURE);
    tokio::time::advance(STDERR_DRAIN_WINDOW).await;
    assert!(log.text().is_empty());
    assert!(diagnostics.state.lock().unwrap().pending.is_none());
}

#[tokio::test(start_paused = true)]
async fn next_input_finishes_failed_capture_and_its_timer_cannot_take_the_new_open() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("agent"));
    diagnostics.input(OPEN);
    diagnostics.stderr(b"ENOENT\n");
    diagnostics.output(FAILURE);
    diagnostics.input(SECOND_OPEN);
    diagnostics.stderr(b"ENOSPC\n");
    tokio::time::sleep(STDERR_DRAIN_WINDOW + Duration::from_millis(1)).await;

    let text = log.text();
    assert_eq!(text.matches("ACP session/new rejected").count(), 1);
    assert!(text.contains("ENOENT"));
    assert!(!text.contains("ENOSPC"));
    assert_eq!(
        diagnostics
            .state
            .lock()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .id,
        4
    );
}

#[tokio::test(start_paused = true)]
async fn overlap_drops_attribution_even_if_the_earlier_call_timed_out() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("agent"));
    diagnostics.input(OPEN);
    tokio::time::advance(CAPTURE_WINDOW).await;
    diagnostics.input(SECOND_OPEN);
    diagnostics.stderr(b"EACCES\n");
    diagnostics.output(FAILURE);
    diagnostics.output(br#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603}}"#);
    tokio::time::advance(STDERR_DRAIN_WINDOW).await;

    assert!(log.text().is_empty());
    assert!(diagnostics.state.lock().unwrap().pending.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_relays_the_original_response_and_logs_the_redacted_stderr() {
    use crate::bridge::{Bridge, Outbound};
    use layer3_adapter::{AgentLaunch, AgentSlot};
    use std::collections::BTreeMap;

    let log = Log::default();
    let _guard = log.install();
    let launch = AgentLaunch {
        operation_id: "agent:startup-fixture:open:v1".into(),
        request_sha256: "a".repeat(64),
        agent_id: AgentSlot::new("startup-fixture"),
        cwd: "/tmp".into(),
        home: "/tmp".into(),
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            r#"IFS= read -r request
printf '%s\n' 'Error: spawn /private/fixture/tool ENOENT' >&2
printf '%s\n' "$1""#
                .into(),
            "fixture".into(),
            String::from_utf8(FAILURE.to_vec()).unwrap(),
        ],
        env: BTreeMap::new(),
    };
    let bridge = Bridge::start(&launch, &BTreeMap::new()).unwrap();
    let mut output = bridge.subscribe();
    assert!(bridge.send(OPEN.to_vec()).await);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), output.recv())
            .await
            .unwrap()
            .unwrap(),
        Outbound::Frame(FAILURE.to_vec()),
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while !log.text().contains("ACP session/new rejected") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    bridge.terminate().await.unwrap();

    let text = log.text();
    assert!(text.contains("ENOENT"), "{text}");
    assert!(!text.contains("/private/fixture/tool"), "{text}");
    assert!(!text.contains("private fixture message"), "{text}");
}
