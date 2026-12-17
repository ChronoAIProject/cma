use super::*;

const TURN: u64 = 3;

async fn long_turn(answer: u64, gap: Option<u64>) -> (Router, Value) {
    let fixture = agents_tests::fixture().await;
    let agent = agents_tests::insert_agent(
        &fixture.store,
        agents_tests::seeded_agent("agt_delivery", AgentStatus::Ready, answer + 1, None),
        vec![],
    )
    .await;
    let access = Arc::new(ResourceAccessService::new(
        fixture.store.clone(),
        Arc::new(shared_agent_tests::Authority(Mutex::new(
            shared_agent_tests::Reply::Member,
        ))),
    ));
    let artifacts = AgentArtifactService::new(fixture.store.clone(), access);
    let service = AnswerDeliverableService::new(fixture.reads(), artifacts.clone());
    let router = super::super::answer_deliverables_router(service)
        .merge(super::super::agent_artifacts_router(artifacts));
    let (status, published) = agents_tests::json_response(
        &router,
        agents_tests::request(
            Method::POST,
            &format!("{ROOT}/artifacts"),
            "owner-a",
            Some("long-turn-result"),
            Some(json!({"name":"result.txt","media_type":"text/plain","content_base64":"YWJj"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, described) = agents_tests::json_response(
        &router,
        agents_tests::request(
            Method::POST,
            &format!("{ROOT}/deliverable-references"),
            "owner-a",
            None,
            Some(json!({"kind":"agent_artifact","id":published["id"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let marker = described["marker"].as_str().unwrap();
    let events = [
        AgentLogKind::TurnStarted {
            turn_sequence: TURN,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "Produce a result".into(),
        },
    ]
    .into_iter()
    .chain((TURN + 2..answer).map(|seq| {
        if gap == Some(seq) {
            return AgentLogKind::ConversationGap { frames: 1 };
        }
        AgentLogKind::ToolCallStarted {
            call_id: format!("call-{seq}"),
            title: "Generate result".into(),
            kind: "other".into(),
            status: "completed".into(),
        }
    }))
    .chain([
        AgentLogKind::AgentMessage {
            content: format!("Final answer\n{marker}\n{marker}"),
        },
        AgentLogKind::TurnCompleted {
            turn_sequence: TURN,
        },
    ]);
    for kind in events {
        fixture
            .store
            .append_agent_log(&agent.id, "2026-09-05T00:00:00Z".into(), kind)
            .await
            .unwrap();
    }

    (router, described)
}

#[tokio::test]
async fn answer_deliverables_list_and_download_after_a_long_legacy_turn() {
    const ANSWER: u64 = TURN + 665;
    let (router, described) = long_turn(ANSWER, None).await;
    let path = format!("{ROOT}/answers/event:{ANSWER}/deliverables");
    let listed = read(&router, &path).await;
    assert_eq!(listed["turn_sequence"], TURN);
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["reference"], described["reference"]);
    let delivery = items[0]["id"].as_str().unwrap();
    let download = format!("{path}/{delivery}/download");
    let (status, body) = agents_tests::response(
        &router,
        agents_tests::request(Method::GET, &download, "owner-a", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&body[..], b"abc");
    let (status, _) = agents_tests::response(
        &router,
        agents_tests::request(Method::GET, &download, "other", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn answer_deliverables_reject_a_gap_across_pages_and_enforce_the_turn_budget() {
    for (span, gap, expected) in [
        (666, Some(TURN + 401), StatusCode::NOT_FOUND),
        (2049, None, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let answer = TURN + span - 1;
        let (router, _) = long_turn(answer, gap).await;
        let (status, value) = agents_tests::json_response(
            &router,
            agents_tests::request(
                Method::GET,
                &format!("{ROOT}/answers/event:{answer}/deliverables"),
                "owner-a",
                None,
                None,
            ),
        )
        .await;
        assert_eq!(status, expected, "{value}");
        if expected == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(value["code"], "answer_preparation_required");
            assert!(value.get("items").is_none());
        }
    }
}
