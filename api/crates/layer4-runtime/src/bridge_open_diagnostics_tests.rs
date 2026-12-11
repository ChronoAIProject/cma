use super::*;
use std::io::{self, Write};

const OPEN: &[u8] = br#"{"jsonrpc":"2.0","id":3,"method":"session/new"}"#;
const SECOND_OPEN: &[u8] = br#"{"jsonrpc":"2.0","id":4,"method":"session/new"}"#;
const LOAD: &[u8] = br#"{"jsonrpc":"2.0","id":"load-before-new","method":"session/load"}"#;
const LOAD_FAILURE: &[u8] = br#"{"jsonrpc":"2.0","id":"load-before-new","error":{"code":-32603}}"#;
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
        self.install_at(tracing::Level::INFO)
    }

    fn install_at(&self, level: tracing::Level) -> tracing::subscriber::DefaultGuard {
        let log = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(level)
                .with_writer(move || log.clone())
                .finish(),
        )
    }

    #[cfg(unix)]
    async fn wait_for(&self, message: &str) -> String {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let text = self.text();
                if text.contains(message) {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("missing {message} in Runtime log:\n{}", self.text()))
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
    let expected_id = Sha256::digest([b"integer:".as_slice(), &3_i64.to_be_bytes()].concat());
    assert!(text.contains(&format!("rpc_id_sha256={expected_id:x}")));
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
    diagnostics.output(br#"{"jsonrpc":"2.0","id":"3","error":{"code":-32603}}"#);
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
        serde_json::from_slice::<Frame<'_>>(OPEN)
            .unwrap()
            .call_id()
            .unwrap()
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
        serde_json::from_slice::<Frame<'_>>(SECOND_OPEN)
            .unwrap()
            .call_id()
            .unwrap()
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

#[tokio::test(start_paused = true)]
async fn unresolved_load_suppresses_the_later_new_calls_stderr_tail() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("agent"));
    diagnostics.input(LOAD);
    diagnostics.input(OPEN);
    diagnostics.stderr(b"ENOENT from the earlier load\n");
    diagnostics.output(FAILURE);
    diagnostics.output(LOAD_FAILURE);
    tokio::time::sleep(STDERR_DRAIN_WINDOW + Duration::from_millis(1)).await;
    assert!(log.text().is_empty());
}

#[tokio::test(start_paused = true)]
async fn resolved_load_allows_an_isolated_new_rejection_without_stderr_attribution() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("agent"));
    diagnostics.input(LOAD);
    diagnostics.stderr(b"ENOENT from the earlier load\n");
    diagnostics.output(LOAD_FAILURE);
    diagnostics.input(OPEN);
    diagnostics.stderr(b"EACCES from the isolated new call\n");
    diagnostics.output(FAILURE);
    tokio::time::sleep(STDERR_DRAIN_WINDOW + Duration::from_millis(1)).await;
    let text = log.text();
    assert_eq!(text.matches("ACP session/new rejected").count(), 1);
    assert!(text.contains("stderr_tail=[]"));
    assert!(text.contains("stderr_source=\"previous_open_on_bridge\""));
    assert!(!text.contains("EACCES"));
    assert!(!text.contains("ENOENT"));
}

#[cfg(unix)]
fn start_subprocess(script: &str, replies: &[&[u8]]) -> crate::bridge::Bridge {
    use layer3_adapter::{AgentLaunch, AgentSlot};
    use std::collections::BTreeMap;

    let mut args = vec!["-c".into(), script.into(), "fixture".into()];
    args.extend(
        replies
            .iter()
            .map(|reply| std::str::from_utf8(reply).unwrap().to_owned()),
    );
    let launch = AgentLaunch {
        operation_id: "agent:startup-fixture:open:v1".into(),
        request_sha256: "a".repeat(64),
        agent_id: AgentSlot::new("startup-fixture"),
        cwd: "/tmp".into(),
        home: "/tmp".into(),
        program: "/bin/sh".into(),
        args,
        env: BTreeMap::new(),
    };
    crate::bridge::Bridge::start(&launch, &BTreeMap::new()).unwrap()
}

#[cfg(unix)]
async fn expect_reply(
    output: &mut tokio::sync::broadcast::Receiver<crate::bridge::Outbound>,
    reply: &[u8],
) {
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), output.recv())
            .await
            .unwrap()
            .unwrap(),
        crate::bridge::Outbound::Frame(reply.to_vec()),
    );
}

#[cfg(unix)]
async fn expect_exit(bridge: &crate::bridge::Bridge) {
    tokio::time::timeout(Duration::from_secs(2), bridge.ended())
        .await
        .expect("fixture child should exit after its final reply");
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_relays_the_original_response_and_logs_the_redacted_stderr() {
    let open = br#"{"jsonrpc":"2.0","id":"cma-rpc-fixture-3","method":"session/new"}"#;
    let failure = br#"{"jsonrpc":"2.0","id":"cma\u002drpc-fixture-3","error":{"code":-32603,"message":"private fixture message"}}"#;
    let log = Log::default();
    let _guard = log.install();
    let bridge = start_subprocess(
        r#"IFS= read -r request
printf '%s\n' 'Error: spawn /private/fixture/tool ENOENT' >&2
printf '%s\n' "$1""#,
        &[failure],
    );
    let mut output = bridge.subscribe();
    assert!(bridge.send(open.to_vec()).await);
    expect_reply(&mut output, failure).await;
    let text = log.wait_for("ACP session/new rejected").await;
    expect_exit(&bridge).await;

    let spawn = text
        .lines()
        .find(|line| line.contains("ACP bridge process spawned"))
        .expect("bridge spawn should be logged at INFO");
    assert!(spawn.contains("event=\"acp_startup\" phase=\"process_spawned\""));
    let agent_digest = Sha256::digest(b"startup-fixture");
    assert!(spawn.contains(&format!("agent_sha256={agent_digest:x}")));
    assert!(spawn.contains("elapsed_ms="));
    assert!(!spawn.contains("startup-fixture"));

    let expected_id = Sha256::digest(b"string:cma-rpc-fixture-3");
    assert!(
        text.contains(&format!("rpc_id_sha256={expected_id:x}")),
        "{text}"
    );
    assert!(text.contains("ENOENT"), "{text}");
    assert!(!text.contains("rpc-fixture-3"), "{text}");
    assert!(!text.contains("/private/fixture/tool"), "{text}");
    assert!(!text.contains("private fixture message"), "{text}");
}

#[cfg(unix)]
const CONTINUE: &[u8] = br#"{"jsonrpc":"2.0","method":"fixture/continue"}"#;

#[cfg(unix)]
#[tokio::test]
async fn bridge_does_not_attribute_delayed_load_stderr_to_a_later_new_failure() {
    let log = Log::default();
    let _guard = log.install_at(tracing::Level::DEBUG);
    let bridge = start_subprocess(
        r#"IFS= read -r load
printf '%s\n' "$1"
IFS= read -r new
printf '%s\n' 'ENOENT from the previous load' >&2
IFS= read -r continue_fixture
printf '%s\n' "$2""#,
        &[LOAD_FAILURE, FAILURE],
    );
    let mut output = bridge.subscribe();
    assert!(bridge.send(LOAD.to_vec()).await);
    expect_reply(&mut output, LOAD_FAILURE).await;
    assert!(bridge.send(OPEN.to_vec()).await);
    // The stderr reader observed the delayed load bytes while the new request was pending.
    log.wait_for("agent bridge wrote diagnostics").await;
    assert!(bridge.send(CONTINUE.to_vec()).await);
    expect_reply(&mut output, FAILURE).await;
    let text = log.wait_for("ACP session/new rejected").await;
    expect_exit(&bridge).await;

    let id = Sha256::digest([b"integer:".as_slice(), &3_i64.to_be_bytes()].concat());
    assert!(text.contains(&format!("rpc_id_sha256={id:x}")), "{text}");
    assert!(text.contains("stderr_tail=[]"), "{text}");
    assert!(!text.contains("ENOENT"), "{text}");
}

#[cfg(unix)]
#[tokio::test]
async fn bridge_resumes_diagnostics_after_both_overlapping_opens_resolve() {
    let second_failure = br#"{"jsonrpc":"2.0","id":4,"error":{"code":-32603}}"#;
    let log = Log::default();
    let _guard = log.install_at(tracing::Level::DEBUG);
    let bridge = start_subprocess(
        r#"IFS= read -r load
IFS= read -r first_new
printf '%s\n' "$1" "$2"
IFS= read -r second_new
printf '%s\n' 'EACCES from the isolated new session' >&2
IFS= read -r continue_fixture
printf '%s\n' "$3""#,
        &[LOAD_FAILURE, FAILURE, second_failure],
    );
    let mut output = bridge.subscribe();
    assert!(bridge.send(LOAD.to_vec()).await);
    assert!(bridge.send(OPEN.to_vec()).await);
    expect_reply(&mut output, LOAD_FAILURE).await;
    expect_reply(&mut output, FAILURE).await;

    assert!(bridge.send(SECOND_OPEN.to_vec()).await);
    log.wait_for("agent bridge wrote diagnostics").await;
    assert!(bridge.send(CONTINUE.to_vec()).await);
    expect_reply(&mut output, second_failure).await;

    let id = Sha256::digest([b"integer:".as_slice(), &4_i64.to_be_bytes()].concat());
    let text = log.wait_for(&format!("rpc_id_sha256={id:x}")).await;
    expect_exit(&bridge).await;
    assert!(text.contains("rpc_error=-32603"), "{text}");
    assert!(text.contains("stderr_tail=[]"), "{text}");
    assert!(
        text.contains("stderr_source=\"previous_open_on_bridge\""),
        "{text}"
    );
    assert!(!text.contains("EACCES"), "{text}");
    assert_eq!(
        text.matches("ACP session/new rejected").count(),
        1,
        "{text}"
    );
}

#[tokio::test(start_paused = true)]
async fn native_open_observations_require_the_matching_failed_open_and_safe_fields() {
    let log = Log::default();
    let _guard = log.install();
    let diagnostics = Arc::new(OpenDiagnostics::new("private-fixture"));
    diagnostics.input(OPEN);
    let mut frame = serde_json::json!({
        "jsonrpc":"2.0","id":4,"error":{"code":-32603,"message":"private text",
        "data":{"nativeOpen":{"thread/start":["mcp_handshake_timeout",30001],"model/list":["ok",42],
        "config/read":["private class",9],"private method":["ok",1]}}}
    });
    diagnostics.output(&serde_json::to_vec(&frame).unwrap());
    assert!(log.text().is_empty());
    frame["id"] = 3.into();
    diagnostics.output(&serde_json::to_vec(&frame).unwrap());
    let text = log.text();
    assert_eq!(text.matches("ACP native Open operation").count(), 2);
    assert!(
        text.contains("thread/start")
            && text.contains("mcp_handshake_timeout")
            && text.contains("30001")
    );
    assert!(text.contains("model/list") && text.contains("42"));
    assert!(!text.contains("private"));
}
