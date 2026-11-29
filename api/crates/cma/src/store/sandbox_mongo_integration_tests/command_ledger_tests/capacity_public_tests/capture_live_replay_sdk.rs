use super::*;
use axum::response::Response;
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStdout, Command};

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set and the installed Web dependencies"]
async fn web_sdk_reconnects_after_cursor_one_during_live_mongo_writes() {
    for writer_on in [true, false] {
        tokio::time::timeout(Duration::from_secs(40), exercise(writer_on))
            .await
            .unwrap_or_else(|_| {
                panic!("Web SDK replay timed out with incremental text {writer_on}")
            });
    }
}

async fn exercise(writer_on: bool) {
    let fixture = ReplayFixture::open(true, true).await;
    let (admitted, command) = oneshot::channel();
    let admitted = Arc::new(Mutex::new(Some(admitted)));
    let submitter = fixture.submitter.clone();
    let reader = fixture.reader.clone();
    let agent = fixture.agent.clone();
    let app = Router::new().fallback(move |mut incoming: Request<Body>| {
        let (submitter, reader, agent, admitted) = (
            submitter.clone(),
            reader.clone(),
            agent.clone(),
            admitted.clone(),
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
                    let (parts, body) = response.into_parts();
                    // Close the POST stream after its first two durable frames.
                    let cut = body
                        .into_data_stream()
                        .take(2)
                        .enumerate()
                        .map(|(index, bytes)| {
                            let bytes = bytes.unwrap();
                            assert_eq!(frame(&bytes).unwrap().0, index as u64);
                            Ok::<_, std::convert::Infallible>(bytes)
                        });
                    Response::from_parts(parts, Body::from_stream(cut))
                }
                Method::GET => reader.oneshot(incoming).await.unwrap(),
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
    let mut sdk = Command::new("node")
        .current_dir(web)
        .arg("scripts/responses-mongo-replay.mjs")
        .arg(endpoint)
        .arg(fixture.agent.id.as_str())
        .arg(writer_on.to_string())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut observations = BufReader::new(sdk.stdout.take().unwrap()).lines();
    let (command_id, dispatched) = command.await.unwrap();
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
    eprintln!("Web SDK cursor-1 replay passed with incremental text {writer_on}");
    server.abort();
    let _ = server.await;
    fixture.client.database(&fixture.name).drop().await.unwrap();
}

async fn next_observation(lines: &mut tokio::io::Lines<BufReader<ChildStdout>>) -> String {
    lines
        .next_line()
        .await
        .unwrap()
        .expect("Web SDK exited before reporting the expected result")
}
