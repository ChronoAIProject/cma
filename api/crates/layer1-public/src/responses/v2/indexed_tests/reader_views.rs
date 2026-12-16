use super::*;
use layer2_core::resource_access::{AgentShareAudience, CreateAgentShareLink};
use layer2_core::sandbox::agent_observation::observation_scope;

const ANSWER: &str = "fixture answer";
const CALL: &str = "fixture-call";
const OUTPUT: &str = "fixture output";
const META: &str = "fixture metadata";

async fn fixture_turn(answer: bool) -> IndexedFixture {
    let mut kinds = beginning();
    kinds.extend([tool(CALL, "running"), output(CALL, OUTPUT)]);
    if answer {
        kinds.push(message(ANSWER));
    }
    kinds.extend([
        update(CALL, "completed"),
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    ]);
    make_bound(kinds).await
}

async fn accept_link(f: &IndexedFixture, reader: &str, mode: ShareMode) {
    let value = if mode == ShareMode::View { "1" } else { "2" }.repeat(64);
    let link = f
        .access
        .create_agent_share_link(
            &context("owner-a"),
            None,
            CreateAgentShareLink {
                agent_id: f.agent.id.clone(),
                audience: AgentShareAudience::Public,
                mode,
                token: value.clone(),
                idempotency_key: reader.into(),
            },
        )
        .await
        .unwrap();
    f.access
        .redeem_agent_share_link(&context(reader), None, &link.share.id, &value)
        .await
        .unwrap();
}

async fn accept_organization(f: &IndexedFixture) -> ResourceShare {
    f.access
        .change_share(
            &context("owner-a"),
            Some("fixture-credential"),
            ShareCommand {
                selector: ResourceSelector::Agent {
                    agent_id: f.agent.id.clone(),
                },
                change: ShareChange::Create {
                    target_org_id: SubjectId::new("org"),
                    mode: ShareMode::View,
                },
                expected_share_revision: None,
                idempotency_key: "fixture-org".into(),
            },
        )
        .await
        .unwrap()
        .share
}

async fn read(router: &Router, path: &str, reader: &str) -> Value {
    let (status, value) = read_json(router, Method::GET, path, reader, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value
}

async fn response_pages(
    router: &Router,
    path: &str,
    reader: &str,
    changes: usize,
    head: u64,
) -> Vec<Value> {
    let mut items = Vec::new();
    let path = format!("{path}/output");
    let mut next = path.clone();
    let mut previous = 0;
    for _ in 0..=changes {
        let page = read(router, &next, reader).await;
        let data = page["data"].as_array().unwrap();
        assert!(data.len() <= 1);
        assert!(serde_json::to_vec(data).unwrap().len() <= OUTPUT_PAGE_BYTES);
        assert_eq!(page["through"], head);
        assert_eq!(page["response_id"], path.split('/').nth(4).unwrap());
        items.extend(data.iter().cloned());
        let more = page["has_more"].as_bool().unwrap();
        assert_eq!(more, !page["next_after"].is_null());
        if !more {
            return items;
        }
        if reader != "owner-a" {
            assert!(!data.is_empty(), "a continuation requires an output item");
        }
        let cursor = page["next_after"].as_str().unwrap();
        let ordinal: u64 = cursor.strip_prefix("indexed:").unwrap().parse().unwrap();
        assert!(ordinal > previous);
        previous = ordinal;
        next = format!("{path}?after={cursor}");
    }
    panic!("output pages did not terminate");
}

async fn replay(router: &Router, path: &str, reader: &str) -> Vec<Value> {
    let response = router
        .clone()
        .oneshot(request(Method::GET, path, reader, None, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(3),
        axum::body::to_bytes(response.into_body(), 100_000),
    )
    .await
    .unwrap()
    .unwrap();
    events(&bytes)
}

fn shared_events(frames: &[Value], answer: bool) {
    assert_eq!(frames.last().unwrap()["type"], "response.completed");
    assert_eq!(
        frames
            .iter()
            .filter(|event| event["type"] == "response.completed")
            .count(),
        1
    );
    assert_eq!(
        frames
            .iter()
            .filter(|event| event["type"] == "response.output_text.done")
            .count(),
        usize::from(answer)
    );
    for (sequence, frame) in frames.iter().enumerate() {
        assert_eq!(frame["sequence_number"], sequence as u64);
        assert_ne!(frame["type"], "error");
        if let Some(index) = frame.get("output_index") {
            assert_eq!(index, 0);
        }
    }
    let wire = serde_json::to_string(frames).unwrap();
    for value in [CALL, OUTPUT, META, "response.mcp_call", "mcp_call"] {
        assert!(!wire.contains(value));
    }
}

fn ordinary_router(state: &crate::responses::v2::ResponsesV2State, f: &IndexedFixture) -> Router {
    let mut state = state.clone();
    state.reads = f.reads.with_response_logs(Some(Arc::new(Legacy {
        indexed: f.source.clone(),
        bounded: true,
        switch: AtomicBool::new(false),
    })));
    crate::responses::v2::router(state)
}

#[path = "command_reader_views.rs"]
mod command_reader_views;

#[tokio::test]
async fn indexed_response_pages_and_replay_follow_the_reader_view() {
    let readers = ["owner-a", "viewer", "writer", "reader"];
    for owner_first in [true, false] {
        let f = fixture_turn(true).await;
        let (state, receipt) = state(&f).await;
        let org = accept_organization(&f).await;
        accept_link(&f, "viewer", ShareMode::View).await;
        accept_link(&f, "writer", ShareMode::ViewWrite).await;
        let ordinary = ordinary_router(&state, &f);
        let indexed = crate::responses::v2::router(state.clone());
        let (reads, custody, _) = super::super::super::super::shared_tests::install(
            f.reads.clone(),
            f.store.clone(),
            &f.agent,
        );
        let mut subscriber = reads
            .authorize_event_stream(&context("owner-a"), None, &f.agent.id)
            .await
            .unwrap();
        let _subscription = observation_scope(custody.clone(), async {
            reads
                .observe_output_stream(&mut subscriber)
                .unwrap()
                .unwrap()
        })
        .await;
        let mut observed = state;
        observed.reads = reads;
        let observed = crate::responses::v2::router(observed);
        let path = format!(
            "/api/v2/responses/{}",
            receipt.response_id.unwrap().as_str()
        );
        let event_path = format!("{path}/events");
        let mut order = readers;
        if !owner_first {
            order.reverse();
        }
        observation_scope(custody, async {
            for _ in 0..2 {
                for reader in order {
                    let owner = reader == "owner-a";
                    let response = read(&observed, &path, reader).await;
                    assert_eq!(response, read(&ordinary, &path, reader).await);
                    assert_eq!(response["status"], "completed");
                    let output = response["output"].as_array().unwrap();
                    assert_eq!(output.len(), if owner { 2 } else { 1 });
                    assert_eq!(output.last().unwrap()["content"][0]["text"], ANSWER);
                    if owner {
                        assert_eq!(output[0]["cma:output"]["text"], OUTPUT);
                        assert_eq!(response["metadata"]["fixture"], META);
                    } else {
                        assert_eq!(response["metadata"], json!({}));
                    }
                    let pages =
                        response_pages(&observed, &path, reader, 3, f.agent.conversation.last_seq)
                            .await;
                    assert_eq!(&pages, output);
                }
            }
        })
        .await;
        for reader in order {
            let full = replay(&observed, &event_path, reader).await;
            let resumed =
                replay(&observed, &format!("{event_path}?starting_after=1"), reader).await;
            assert_eq!(resumed, full[2..]);
            if reader == "owner-a" {
                assert_eq!(full.last().unwrap()["type"], "response.completed");
                assert!(full
                    .iter()
                    .any(|frame| frame["type"] == "response.mcp_call.completed"));
            } else {
                shared_events(&full, true);
                assert_eq!(full, replay(&ordinary, &event_path, reader).await);
            }
        }

        let response = indexed
            .clone()
            .oneshot(request(Method::GET, &event_path, "reader", None, None))
            .await
            .unwrap();
        let mut body = response.into_body().into_data_stream();
        assert_eq!(
            events(&body.next().await.unwrap().unwrap())[0]["type"],
            "response.created"
        );
        f.access
            .change_share(
                &context("owner-a"),
                None,
                ShareCommand {
                    selector: org.selector,
                    change: ShareChange::Revoke { share_id: org.id },
                    expected_share_revision: Some(org.revision),
                    idempotency_key: "fixture-revoke".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            events(&body.next().await.unwrap().unwrap())[0]["type"],
            "error"
        );
        for suffix in ["", "/output", "/events"] {
            assert_eq!(
                read_json(
                    &indexed,
                    Method::GET,
                    &format!("{path}{suffix}"),
                    "reader",
                    None
                )
                .await
                .0,
                StatusCode::NOT_FOUND,
            );
        }
        assert_eq!(
            read(&indexed, &path, "owner-a").await["status"],
            "completed"
        );
    }
}

#[tokio::test]
async fn indexed_response_without_a_message_keeps_its_terminal_event() {
    let f = fixture_turn(false).await;
    let (state, receipt) = state(&f).await;
    accept_organization(&f).await;
    let ordinary = ordinary_router(&state, &f);
    let indexed = crate::responses::v2::router(state);
    let path = format!(
        "/api/v2/responses/{}",
        receipt.response_id.unwrap().as_str()
    );
    let response = read(&indexed, &path, "reader").await;
    assert_eq!(response, read(&ordinary, &path, "reader").await);
    assert_eq!(response["output"], json!([]));
    assert!(
        response_pages(&indexed, &path, "reader", 2, f.agent.conversation.last_seq,)
            .await
            .is_empty()
    );
    let frames = replay(&indexed, &format!("{path}/events"), "reader").await;
    shared_events(&frames, false);
    assert_eq!(frames.len(), 3);
}

#[tokio::test]
async fn indexed_output_checks_a_tool_point_for_each_reader_view() {
    let mut f = fixture_turn(true).await;
    f.mutate(|data| {
        let seq = data.changes[0].source_sequence;
        data.rows.get_mut(&seq).unwrap().kind = message("fixture replacement");
    });
    let (state, receipt) = state(&f).await;
    accept_organization(&f).await;
    let indexed = crate::responses::v2::router(state);
    let path = format!(
        "/api/v2/responses/{}/output",
        receipt.response_id.unwrap().as_str()
    );
    for reader in ["owner-a", "reader"] {
        let (status, body) = read_json(&indexed, Method::GET, &path, reader, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    }
}

#[tokio::test]
async fn indexed_pages_and_replay_advance_between_messages() {
    const SECOND: &str = "second fixture answer";
    let mut kinds = beginning();
    for (group, answer) in [Some(ANSWER), Some(SECOND), None].into_iter().enumerate() {
        for n in 0..24 {
            let call = format!("{CALL}-{group}-{n}");
            kinds.extend([tool(&call, "running"), update(&call, "completed")]);
        }
        if let Some(answer) = answer {
            kinds.push(message(answer));
        }
    }
    kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 4 });
    let f = make_bound(kinds).await;
    let (state, receipt) = state(&f).await;
    accept_organization(&f).await;
    let ordinary = ordinary_router(&state, &f);
    let indexed = crate::responses::v2::router(state);
    let path = format!(
        "/api/v2/responses/{}",
        receipt.response_id.unwrap().as_str()
    );
    for order in [["reader", "owner-a"], ["owner-a", "reader"]] {
        for reader in order {
            let response = read(&indexed, &path, reader).await;
            assert_eq!(response, read(&ordinary, &path, reader).await);
            let before = f.source.counts.probes.load(Ordering::SeqCst);
            let items = response_pages(
                &indexed,
                &path,
                reader,
                f.source.data.changes.len(),
                f.agent.conversation.last_seq,
            )
            .await;
            assert_eq!(Some(&items), response["output"].as_array());
            if reader == "reader" {
                assert_eq!(items.len(), 2);
                assert!(f.source.counts.probes.load(Ordering::SeqCst) - before < 32);
                let events_path = format!("{path}/events");
                let frames = replay(&indexed, &events_path, reader).await;
                assert_eq!(frames, replay(&ordinary, &events_path, reader).await);
                assert_eq!(frames.last().unwrap()["type"], "response.completed");
                assert_eq!(frames[7]["type"], "response.output_item.done");
                let resumed =
                    replay(&indexed, &format!("{events_path}?starting_after=7"), reader).await;
                assert_eq!(resumed, frames[8..]);
                assert_eq!(
                    resumed
                        .iter()
                        .filter(|frame| frame["type"] == "response.output_text.done")
                        .map(|frame| frame["text"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    [SECOND]
                );
            }
        }
    }
}

#[tokio::test]
async fn indexed_pages_check_the_current_tool_for_each_reader_view() {
    for (invalid_ordinal, order) in [
        (false, ["reader", "owner-a"]),
        (true, ["owner-a", "reader"]),
    ] {
        let mut kinds = beginning();
        kinds.extend([
            tool(CALL, "running"),
            update(CALL, "completed"),
            message(ANSWER),
            output(CALL, OUTPUT),
            AgentLogKind::TurnCompleted { turn_sequence: 4 },
        ]);
        let mut f = make_bound(kinds).await;
        f.mutate(|data| {
            let last_change = data.changes.last().unwrap().source_sequence;
            let current = data.tools.get_mut(CALL).unwrap();
            assert!(current.output_sequence.unwrap() > last_change);
            if invalid_ordinal {
                current.item_ordinal += 1;
            } else {
                current.output_sequence = Some(last_change);
            }
        });
        let (state, receipt) = state(&f).await;
        accept_organization(&f).await;
        let indexed = crate::responses::v2::router(state);
        let path = format!(
            "/api/v2/responses/{}",
            receipt.response_id.unwrap().as_str()
        );
        for reader in order {
            for suffix in ["/output", ""] {
                let (status, body) = read_json(
                    &indexed,
                    Method::GET,
                    &format!("{path}{suffix}"),
                    reader,
                    None,
                )
                .await;
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
            }
        }
    }
}

#[tokio::test]
async fn indexed_text_replay_keeps_message_positions_across_tool_changes() {
    let mut kinds = beginning();
    kinds.extend([
        tool(CALL, "running"),
        AgentLogKind::AgentMessageDelta {
            offset: 0,
            content: ANSWER.into(),
        },
        update(CALL, "completed"),
        message(ANSWER),
        AgentLogKind::TurnCompleted { turn_sequence: 4 },
    ]);
    let f = make_bound(kinds).await;
    let (state, receipt) = state(&f).await;
    accept_organization(&f).await;
    let indexed = crate::responses::v2::router(state);
    let path = format!(
        "/api/v2/responses/{}",
        receipt.response_id.unwrap().as_str()
    );
    let response = read(&indexed, &path, "reader").await;
    assert_eq!(response["output"].as_array().unwrap().len(), 1);
    assert_eq!(response["output"][0]["content"][0]["text"], ANSWER);
    let hidden = read(
        &indexed,
        &format!("{path}/output?after=indexed:2"),
        "reader",
    )
    .await;
    assert_eq!(hidden["data"], json!([]));
    assert_eq!(hidden["has_more"], false);
    assert!(hidden["next_after"].is_null());
    let event_path = format!("{path}/events");
    let frames = replay(&indexed, &event_path, "reader").await;
    shared_events(&frames, true);
    let resumed = replay(
        &indexed,
        &format!("{event_path}?starting_after=4"),
        "reader",
    )
    .await;
    assert_eq!(resumed, frames[5..]);
}
