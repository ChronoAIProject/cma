use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, Request, StatusCode},
    Router,
};
use layer2_core::sandbox::AgentReadService;
use serde_json::{json, Value};
use tower::ServiceExt;

pub(in super::super) struct ControlPost {
    router: Router,
    context: CallerContext,
    path: String,
    body: String,
}

impl ControlPost {
    pub(super) async fn send_now(
        store: &Arc<MongoSandboxStore>,
        agent: &Agent,
        target: &TargetedResponse,
        source: &QueuedCancellationTarget,
    ) -> Self {
        let mut post = Self::new(store, agent, target, true).await;
        post.path = format!(
            "/api/v2/agents/{}/responses/{}/send-now",
            agent.id, source.response_id
        );
        post.body = json!({
            "source_command_id": source.source_command_id,
            "expected_command_revision": source.expected_command_revision,
            "active_response_id": target.response_id,
            "turn_sequence": target.turn_sequence,
            "expected_agent_revision": agent.revision,
        })
        .to_string();
        post
    }

    pub(in super::super) async fn new(
        store: &Arc<MongoSandboxStore>,
        agent: &Agent,
        target: &TargetedResponse,
        paired: bool,
    ) -> Self {
        let (commands, context) = public_service(store, agent).await;
        let reads = AgentReadService::new(
            store.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
        );
        let router = layer1_public::responses::v2::router(
            layer1_public::responses::v2::ResponsesV2State::new(
                layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
                commands,
                reads,
            ),
        );
        let mut body = json!({
            "turn_sequence": target.turn_sequence,
            "expected_agent_revision": agent.revision
        });
        let action = if paired {
            body["text"] = json!("Replacement message");
            "interrupt"
        } else {
            body["command"] = json!({"type": "cancel"});
            "controls"
        };
        Self {
            router,
            context,
            path: format!(
                "/api/v2/agents/{}/responses/{}/{action}",
                agent.id, target.response_id
            ),
            body: body.to_string(),
        }
    }

    pub(in super::super) async fn send(&self) -> (StatusCode, HeaderMap, Value) {
        let caller = &self.context.caller;
        let request = Request::post(&self.path)
            .header("content-type", "application/json")
            .header("idempotency-key", "exact-control")
            .extension(layer1_public::AuthenticatedSubject(caller.subject.clone()))
            .extension(caller.authorization.clone())
            .extension(self.context.clone())
            .extension(layer1_public::DelegatedCredential::new("fixture".into()))
            .body(Body::from(self.body.clone()))
            .unwrap();
        let (parts, body) = self
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap()
            .into_parts();
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        (
            parts.status,
            parts.headers,
            serde_json::from_slice(&bytes).unwrap(),
        )
    }

    pub(in super::super) async fn assert_replay(&self, store: &MongoSandboxStore, paired: bool) {
        let (status, _, accepted) = self.send().await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        assert!(accepted["control"]["receipt"]["command_id"].is_string());
        if paired {
            assert!(accepted["response"]["receipt"]["response_id"].is_string());
            assert!(accepted["response"]["receipt"]["command_id"].is_string());
            assert_ne!(
                accepted["control"]["receipt"]["command_id"],
                accepted["response"]["receipt"]["command_id"]
            );
        }
        let (status, _, replay) = self.send().await;
        assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
        assert_eq!(replay, accepted);
        let admitted = if paired { 2 } else { 1 };
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            1 + admitted
        );
        assert_eq!(
            store
                .command_authorization_audits
                .count_documents(doc! {})
                .await
                .unwrap(),
            admitted
        );
    }
}

async fn reject_orphan_outcome(paired: bool) {
    let (client, name) = database("control_source_outcome").await;
    let (store, agent, request, source) = composed(&name, &client).await;
    let store = Arc::new(store);
    let post = ControlPost::new(&store, &agent, &request.target, paired).await;
    let id = doc! { "_id": source.receipt.envelope.command_id.as_str() };
    store
        .agent_commands
        .update_one(id.clone(), doc! { "$set": { "turn_cancel_outcome": {} } })
        .await
        .unwrap();
    let before = snapshot(&store).await;
    let (status, _, error) = post.send().await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "orphan outcome must refuse admission: {error}"
    );
    assert_eq!(error["error"]["code"], "response_unavailable");
    assert_eq!(snapshot(&store).await, before);
    store
        .agent_commands
        .update_one(id, doc! { "$unset": { "turn_cancel_outcome": "" } })
        .await
        .unwrap();
    post.assert_replay(&store, paired).await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_stop_rejects_orphan_source_outcome_before_admission() {
    reject_orphan_outcome(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_pair_rejects_orphan_source_outcome_before_admission() {
    reject_orphan_outcome(true).await;
}
