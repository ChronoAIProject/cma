use super::*;
use axum::response::Response;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::Notify;

struct ReplayProgressDirectory(PathBuf);

impl ReplayProgressDirectory {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("cma-web-sdk-replay-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for ReplayProgressDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set and the installed Web dependencies"]
async fn web_sdk_reconnects_after_cursor_one_during_live_mongo_writes() {
    for writer_on in [true, false] {
        let directory = ReplayProgressDirectory::new();
        let progress_path = directory.0.join("progress.json");
        let mut sdk = None;
        if tokio::time::timeout(
            Duration::from_secs(40),
            exercise(writer_on, &progress_path, &mut sdk),
        )
        .await
        .is_err()
        {
            if let Some(mut child) = sdk.take() {
                match tokio::time::timeout(Duration::from_secs(2), child.kill()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => eprintln!("Could not terminate Web SDK child: {error}"),
                    Err(_) => eprintln!("Timed out reaping Web SDK child"),
                }
            }
            let progress = std::fs::read_to_string(&progress_path)
                .unwrap_or_else(|error| format!("progress unavailable ({})", error.kind()));
            panic!("Web SDK replay timed out with incremental text {writer_on}: {progress}");
        }
    }
}

async fn exercise(writer_on: bool, progress_path: &Path, sdk: &mut Option<Child>) {
    let fixture = ReplayFixture::open(true, true).await;
    let (admitted, command) = oneshot::channel();
    let admitted = Arc::new(Mutex::new(Some(admitted)));
    let replay_resumed = Arc::new(Notify::new());
    let replay_resumed_by_request = replay_resumed.clone();
    let submitter = fixture.submitter.clone();
    let reader = fixture.reader.clone();
    let agent = fixture.agent.clone();
    let app = Router::new().fallback(move |mut incoming: Request<Body>| {
        let (submitter, reader, agent, admitted, replay_resumed) = (
            submitter.clone(),
            reader.clone(),
            agent.clone(),
            admitted.clone(),
            replay_resumed_by_request.clone(),
        );
        async move {
            let method = incoming.method().clone();
            let mut context = request(&agent, method.clone(), incoming.uri().path(), None);
            std::mem::swap(incoming.extensions_mut(), context.extensions_mut());
            let request_id = incoming.headers()["x-request-id"].clone();
            let mut response = match method {
                Method::POST => {
                    let response = submitter.oneshot(incoming).await.unwrap();
                    assert_eq!(response.status(), StatusCode::OK);
                    let id = AgentCommandId(
                        response.headers()["x-cma-command-id"]
                            .to_str()
                            .unwrap()
                            .into(),
                    );
                    let (dispatched, ready) = oneshot::channel();
                    admitted
                        .lock()
                        .await
                        .take()
                        .expect("one POST")
                        .send((id, dispatched))
                        .unwrap();
                    ready.await.unwrap();
                    cut_stream(response, 0, 1)
                }
                Method::GET => {
                    let first_replay = incoming.uri().query() == Some("starting_after=1");
                    let response = reader.oneshot(incoming).await.unwrap();
                    assert_eq!(response.status(), StatusCode::OK);
                    if first_replay {
                        // Deliver the first text delta at cursor 4, then close the stream.
                        cut_stream(response, 2, 4)
                    } else {
                        replay_resumed.notify_one();
                        response
                    }
                }
                _ => panic!("unexpected SDK method {method}"),
            };
            response.headers_mut().insert("x-request-id", request_id);
            response
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web");
    let child = Command::new("node")
        .current_dir(web)
        .arg("scripts/responses-mongo-replay.mjs")
        .arg(endpoint)
        .arg(fixture.agent.id.as_str())
        .arg(writer_on.to_string())
        .arg(progress_path)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let sdk = sdk.insert(child);
    let mut observations = BufReader::new(sdk.stdout.take().unwrap()).lines();
    let (command_id, dispatched) = tokio::select! {
        result = command => result.unwrap(),
        status = sdk.wait() => panic!("Web SDK exited before the first POST: {}", status.unwrap()),
    };
    let writer = fixture.dispatch(&command_id).await;
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        writer.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        writer_on,
    );
    let mut assembly = AgentMessageAssembly::default();
    let (captured, resume) = fixture.source.gate.arm().await;
    dispatched.send(()).unwrap();
    let before = captured.await.unwrap();
    let turn = before.conversation.active_turn.unwrap();
    let generation = before.conversation.runtime_generation.unwrap();
    append(
        &recorder,
        &fixture.agent,
        generation,
        &mut assembly,
        "part A",
    )
    .await;
    if writer_on {
        assert_advanced(&before, &writer, turn, "part A").await;
        let (captured, resume_second) = fixture.source.gate.arm().await;
        resume.send(()).unwrap();
        let second = captured.await.unwrap();
        append(
            &recorder,
            &fixture.agent,
            generation,
            &mut assembly,
            " part B",
        )
        .await;
        assert_advanced(&second, &writer, turn, " part B").await;
        resume_second.send(()).unwrap();
        assert_eq!(
            next_observation(&mut observations).await,
            "first-live-delta"
        );
        let active = writer.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(active.conversation.active_turn, Some(turn));
        // The second GET reaches the server while the Mongo turn is still active.
        replay_resumed.notified().await;
    } else {
        append(
            &recorder,
            &fixture.agent,
            generation,
            &mut assembly,
            " part B",
        )
        .await;
        let durable = writer
            .agent_log(&before.id, before.conversation.last_seq, 32)
            .await
            .unwrap();
        assert!(durable
            .iter()
            .all(|entry| !matches!(entry.kind, AgentLogKind::AgentMessageDelta { .. })));
        resume.send(()).unwrap();
    }
    complete(&recorder, &before, &mut assembly).await;
    assert_eq!(
        next_observation(&mut observations).await,
        command_id.as_str()
    );
    assert!(sdk.wait().await.unwrap().success(), "SDK assertions failed");
    assert!(fixture.failures.lock().unwrap().is_empty());
    fixture
        .assert_settled(&writer, &before, "part A part B")
        .await;
    eprintln!("Web SDK repeated replay passed with incremental text {writer_on}");
    server.abort();
    let _ = server.await;
    fixture.client.database(&fixture.name).drop().await.unwrap();
}

fn cut_stream(response: Response, first: u64, last: u64) -> Response {
    let (parts, body) = response.into_parts();
    let prefix = body
        .into_data_stream()
        .take((last - first + 1) as usize)
        .enumerate()
        .map(move |(index, bytes)| {
            let bytes = bytes.unwrap();
            assert_eq!(frame(&bytes).unwrap().0, first + index as u64);
            Ok::<_, std::convert::Infallible>(bytes)
        });
    Response::from_parts(parts, Body::from_stream(prefix))
}

async fn next_observation(lines: &mut tokio::io::Lines<BufReader<ChildStdout>>) -> String {
    lines
        .next_line()
        .await
        .unwrap()
        .expect("Web SDK exited before reporting the expected result")
}
