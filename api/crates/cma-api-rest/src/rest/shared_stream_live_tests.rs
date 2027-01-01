use super::*;
use layer2_core::sandbox::{
    AgentMessageAssembly, AgentRuntimeUpdate, AgentUpdateRecorder, DurableAgentUpdateRecorder,
};

#[tokio::test(start_paused = true)]
async fn shared_release_fence_catches_up_before_releasing_a_stale_live_batch() {
    let mut f = fixture().await;
    let mut agent = working_agent(&f, []).await;
    let id = agent.id.clone();
    let recorder = DurableAgentUpdateRecorder::new(f.store.clone());
    f.state = f
        .state
        .with_bounded_replay(true)
        .with_updates(recorder.clone());
    let response = crate::agui::router(f.state)
        .oneshot(request("recipient", "starting_after=11&follow=true", true))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    for text in ["first live", "discarded live"] {
        publish_live(
            &recorder,
            &agent,
            &mut AgentMessageAssembly::default(),
            "agent_message_chunk",
            "shared-live",
            text,
        )
        .await;
    }
    let mut body = response.into_body().into_data_stream();
    let frame = body.next().await.unwrap().unwrap();
    let wire = String::from_utf8_lossy(&frame);
    assert!(wire.contains("first live") && !wire.contains("id:"));
    f.store
        .append_agent_log(
            &id,
            agent.updated_at.clone(),
            AgentLogKind::AgentMessage {
                content: "committed after backpressure".into(),
            },
        )
        .await
        .unwrap();
    let revision = agent.revision;
    agent.revision += 1;
    agent.conversation.last_seq = 12;
    f.store.save_agent(revision, agent).await.unwrap();
    let before = tokio::time::Instant::now();
    let mut delivered = String::new();
    for _ in 0..4 {
        let frame = body.next().await.unwrap().unwrap();
        delivered.push_str(&String::from_utf8_lossy(&frame));
    }
    assert!(!delivered.contains("discarded live"));
    assert!(delivered.contains("committed after backpressure"));
    assert!(delivered.find("id: 12").unwrap() < delivered.find("conversationGap").unwrap());
    assert_eq!(
        delivered
            .lines()
            .filter(|line| line.starts_with("id:"))
            .count(),
        1
    );
    assert_eq!(tokio::time::Instant::now(), before);
}

const BEFORE: &str = "allowed-before";
const AFTER: &str = "allowed-after";
const THOUGHT: [&str; 3] = [
    "synthetic-lambda-λ",
    "synthetic-middle-語",
    "synthetic-tail",
];
const APPROVAL: &str = "audience-approval";
const LOCATOR: &str = "synthetic-native-locator";

#[derive(Clone, Copy, Debug)]
enum Transport {
    V2,
    Bounded,
    Legacy,
}

impl Transport {
    fn router(self, f: &Fixture, recorder: Arc<DurableAgentUpdateRecorder>) -> Router {
        match self {
            Self::V2 => {
                use cma_conversation_service::agent_command_service::AgentCommandService;
                let commands = AgentCommandService::new(
                    f.store.clone(),
                    f.access.clone(),
                    Arc::new(crate::conversation::command_test_support::Authority),
                );
                let state = crate::agent_v2::AgentV2State::new(f.state.reads.clone(), commands)
                    .with_updates(recorder);
                crate::agent_v2::router(state)
            }
            Self::Bounded | Self::Legacy => crate::agui::router(
                f.state
                    .clone()
                    .with_updates(recorder)
                    .with_bounded_replay(matches!(self, Self::Bounded)),
            ),
        }
    }

    fn request(self, subject: &str, verified: bool, follow: bool, prefer: bool) -> Request<Body> {
        let mut request = if matches!(self, Self::V2) {
            let mut request = agents::request(
                Method::GET,
                &format!("/api/v2/agents/agt_shared_stream/events?follow={follow}"),
                subject,
                None,
                None,
            );
            request.extensions_mut().insert(context(subject));
            request
                .extensions_mut()
                .insert(DelegatedCredential::new("request-credential".into()));
            request
        } else {
            request(subject, &format!("follow={follow}"), verified)
        };
        if prefer {
            request.headers_mut().insert(
                "prefer",
                "cma-message-bindings, cma-external-approval-v1"
                    .parse()
                    .unwrap(),
            );
        }
        request
    }

    fn is_thought(self, event: &str) -> bool {
        let Some(data) = event.lines().find_map(|line| line.strip_prefix("data: ")) else {
            return false;
        };
        let payload: serde_json::Value = serde_json::from_str(data).unwrap();
        match self {
            Self::V2 => payload["kind"] == "reasoning_summary_delta",
            Self::Bounded | Self::Legacy => payload["type"] == "REASONING_MESSAGE_CONTENT",
        }
    }

    fn is_live(self, event: &str) -> bool {
        match self {
            Self::V2 => event.lines().any(|line| line == "event: cma.agent.live"),
            Self::Bounded | Self::Legacy => event.contains("\"cma:live\":true"),
        }
    }

    fn assert_approval(self, wire: &str) {
        match self {
            Self::V2 => assert!(
                wire.contains(APPROVAL)
                    && wire.contains("\"type\":\"approval_requested\"")
                    && wire.contains("\"type\":\"approval_resolved\""),
                "{self:?}: missing approval request or resolution"
            ),
            Self::Bounded | Self::Legacy => assert!(
                wire.contains("\"op\":\"add\",\"path\":\"/pendingApprovals/audience-approval\"")
                    && wire.contains(
                        "\"op\":\"remove\",\"path\":\"/pendingApprovals/audience-approval\""
                    ),
                "{self:?}: missing approval request or resolution"
            ),
        }
    }
}

async fn working_agent(
    f: &Fixture,
    tail: impl IntoIterator<Item = AgentLogKind>,
) -> layer2_core::sandbox::Agent {
    let id = AgentId("agt_shared_stream".into());
    let mut agent = f.store.get_agent(&id).await.unwrap().unwrap();
    for kind in [
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: 10,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "synthetic request".into(),
        },
    ]
    .into_iter()
    .chain(tail)
    {
        f.store
            .append_agent_log(&id, agent.updated_at.clone(), kind)
            .await
            .unwrap();
        agent.conversation.last_seq += 1;
    }
    let revision = agent.revision;
    agent.revision += 1;
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(10);
    f.store.save_agent(revision, agent.clone()).await.unwrap();
    agent
}

async fn recipient(f: &Fixture, can_resolve: bool, id: &AgentId) -> &'static str {
    let subject = if can_resolve {
        let link_value = "b".repeat(64);
        let created = f
            .access
            .create_agent_share_link(
                &context("owner-a"),
                None,
                CreateAgentShareLink {
                    agent_id: id.clone(),
                    audience: AgentShareAudience::Public,
                    mode: ShareMode::ViewWrite,
                    token: link_value.clone(),
                    idempotency_key: "audience-interaction".into(),
                },
            )
            .await
            .unwrap();
        f.access
            .redeem_agent_share_link(
                &context("recipient-writer"),
                None,
                &created.share.id,
                &link_value,
            )
            .await
            .unwrap();
        "recipient-writer"
    } else {
        "recipient"
    };
    let authorized = f
        .access
        .authorize(
            &context(subject),
            Some("request-credential"),
            &ResourceTarget::Agent {
                agent_id: id.clone(),
            },
            ResourceCapability::ViewHistory,
            AccessPurpose::Read,
        )
        .await
        .unwrap();
    assert_eq!(
        authorized
            .decision
            .allows(ResourceCapability::ResolveApproval),
        can_resolve
    );
    subject
}

async fn publish_live(
    recorder: &DurableAgentUpdateRecorder,
    agent: &layer2_core::sandbox::Agent,
    assembly: &mut AgentMessageAssembly,
    update: &str,
    message: &str,
    text: &str,
) {
    recorder
        .record_update(
            &agent.id,
            1,
            assembly,
            &AgentRuntimeUpdate::Said(
                serde_json::from_value(serde_json::json!({
                    "sessionUpdate": update,
                    "messageId": message,
                    "content": {"type": "text", "text": text}
                }))
                .unwrap(),
            ),
            agent.updated_at.clone(),
        )
        .await
        .unwrap();
}

struct Capture {
    body: axum::body::BodyDataStream,
    bytes: Vec<u8>,
}

impl Capture {
    async fn open(router: &Router, request: Request<Body>, path: Transport, prefer: bool) -> Self {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path:?}: stream open");
        let applied = response
            .headers()
            .get("preference-applied")
            .map(|value| value.to_str().unwrap());
        assert_eq!(
            applied,
            (prefer && matches!(path, Transport::V2)).then_some("cma-external-approval-v1"),
            "{path:?}: preference acknowledgment"
        );
        Self {
            body: response.into_body().into_data_stream(),
            bytes: Vec::new(),
        }
    }

    async fn through(&mut self, marker: &str, path: Transport) {
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !self.contains(marker) {
                let bytes = self
                    .body
                    .next()
                    .await
                    .expect("stream ended before allowed marker");
                self.bytes.extend_from_slice(&bytes.unwrap());
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{path:?}: stream did not reach allowed marker {marker}"));
    }

    fn contains(&self, text: &str) -> bool {
        self.bytes
            .windows(text.len())
            .any(|chunk| chunk == text.as_bytes())
    }

    fn wire(&self) -> &str {
        std::str::from_utf8(&self.bytes).unwrap()
    }

    fn events(&self) -> impl Iterator<Item = &str> {
        self.wire().split_terminator("\n\n")
    }
}

async fn thought_audience(path: Transport) {
    for (can_resolve, prefer) in [(false, false), (true, true)] {
        let f = fixture().await;
        let agent = working_agent(
            &f,
            [
                AgentLogKind::ApprovalRequested {
                    approval_id: APPROVAL.into(),
                    action: Some("read".into()),
                    detail: Some("Review the workspace instructions".into()),
                    runtime_locator: Some(LOCATOR.into()),
                },
                AgentLogKind::ApprovalResolved {
                    approval_id: APPROVAL.into(),
                    decision: "allow".into(),
                },
            ],
        )
        .await;
        let recipient = recipient(&f, can_resolve, &agent.id).await;
        let recorder = DurableAgentUpdateRecorder::new(f.store.clone());
        let router = path.router(&f, recorder.clone());
        let finite_request = || path.request(recipient, true, false, prefer);
        let (status, finite) = agents::response(&router, finite_request()).await;
        assert_eq!(status, StatusCode::OK, "{path:?}: finite replay");
        let follow = |subject, verified| {
            Capture::open(
                &router,
                path.request(subject, verified, true, prefer),
                path,
                prefer,
            )
        };
        let mut shared = follow(recipient, true).await;
        let mut owner = follow("owner-a", true).await;
        let mut personal = if matches!(path, Transport::V2) {
            None
        } else {
            let denied = router
                .clone()
                .oneshot(path.request(recipient, false, true, prefer))
                .await
                .unwrap();
            assert_eq!(
                denied.status(),
                StatusCode::NOT_FOUND,
                "{path:?}: owned-read fallback"
            );
            Some(follow("owner-a", false).await)
        };
        let mut assembly = AgentMessageAssembly::default();
        publish_live(
            &recorder,
            &agent,
            &mut assembly,
            "agent_message_chunk",
            "message",
            BEFORE,
        )
        .await;
        shared.through(BEFORE, path).await;
        owner.through(BEFORE, path).await;
        if let Some(personal) = &mut personal {
            personal.through(BEFORE, path).await;
        }

        for part in THOUGHT {
            publish_live(
                &recorder,
                &agent,
                &mut assembly,
                "agent_thought_chunk",
                "thought",
                part,
            )
            .await;
        }
        let retained = f.store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(retained.conversation.last_seq, agent.conversation.last_seq);
        let (status, after_thought) = agents::response(&router, finite_request()).await;
        assert_eq!(status, StatusCode::OK, "{path:?}: finite replay");
        assert!(
            after_thought == finite,
            "{path:?}: finite replay bytes changed"
        );

        publish_live(
            &recorder,
            &agent,
            &mut assembly,
            "agent_message_chunk",
            "message",
            AFTER,
        )
        .await;
        shared.through(AFTER, path).await;
        owner.through(AFTER, path).await;
        path.assert_approval(shared.wire());
        path.assert_approval(owner.wire());
        assert!(!shared.contains(LOCATOR), "{path:?}: approval projection");
        assert!(
            owner.events().any(|event| path.is_thought(event))
                && THOUGHT.iter().all(|part| owner.contains(part)),
            "{path:?}: owner did not receive all Thought chunks"
        );
        if let Some(personal) = &mut personal {
            personal.through(AFTER, path).await;
            assert!(
                personal.bytes == owner.bytes,
                "{path:?}: owner entry points differ"
            );
        }

        assert!(
            !shared.events().any(|event| path.is_thought(event))
                && THOUGHT.iter().all(|part| !shared.contains(part)),
            "{path:?}: shared viewer received Thought bytes"
        );
        assert!(
            shared.events().filter(|event| path.is_live(event)).eq(owner
                .events()
                .filter(|event| path.is_live(event) && !path.is_thought(event))),
            "{path:?}: allowed live frames differ"
        );
    }
}

fn run_audience_test(path: Transport) {
    // The debug router futures need more than the default test thread stack.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap()
                .block_on(thought_audience(path));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn thought_audience_v2() {
    run_audience_test(Transport::V2);
}

#[test]
fn thought_audience_bounded_agui() {
    run_audience_test(Transport::Bounded);
}

#[test]
fn thought_audience_legacy_agui() {
    run_audience_test(Transport::Legacy);
}
