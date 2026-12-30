use super::*;
use layer2_core::document_artifacts::{
    memory::{MemoryDocumentBlobs, MemoryDocuments},
    DocumentService,
};
#[path = "document_tenant_isolation_tests.rs"]
mod tenant_isolation;

struct RuntimeAuth(Arc<Stub>);
#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for RuntimeAuth {
    async fn authenticate_setup(&self, value: &str) -> Result<(), AgentAccessError> {
        self.0.authenticate_setup(value).await
    }
    async fn authenticate(&self, value: &str) -> Result<AgentAccessRequester, AgentAccessError> {
        let mut identity = self.0.authenticate(value).await?;
        identity.agent_id = AgentId(format!("agt_{}", "a".repeat(32)));
        identity.creation.agent_id = identity.agent_id.clone();
        Ok(identity)
    }
}
fn fixture(stub: &Arc<Stub>) -> Router {
    let service = DocumentService::new(
        Arc::new(MemoryDocuments::default()),
        Arc::new(MemoryDocumentBlobs::default()),
    );
    agent_tools_router(
        PROBLEMS,
        Arc::new(RuntimeAuth(stub.clone())),
        stub.clone(),
        Some(service),
        "https://cma.example",
    )
}
fn publish(markdown: String) -> Value {
    rpc(
        "tools/call",
        json!({"name":"publish_document","arguments":{"request_key":"write-a-spec","title":"Reviewed design","markdown":markdown}}),
    )
}

#[tokio::test]
async fn document_tool_request_accepts_the_body_limit_and_refuses_one_more_byte() {
    let stub = Stub::new(true);
    let app = fixture(&stub);
    let command = publish("# Fixture\n".into());
    let encoded = command.to_string();

    for (size, status) in [
        (6_307_840, StatusCode::OK),
        (6_307_841, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        // JSON whitespace counts toward the request budget without enlarging
        // the Markdown or requiring a different document fixture.
        let mut padded = encoded.as_bytes().to_vec();
        padded.resize(size, b' ');
        let mut request = request(&stub, &command);
        *request.body_mut() = Body::from(padded);
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "body size {size}");
        let response = body(response).await;
        if status == StatusCode::OK {
            assert_eq!(response["jsonrpc"], "2.0");
            assert_eq!(response["id"], 7);
            assert_eq!(response["result"]["isError"], false, "{response}");
            assert_eq!(
                response["result"]["structuredContent"]["document"]["title"],
                "Reviewed design"
            );
        } else {
            assert_eq!(response, json!({"error":"MCP request body is too large"}));
        }
    }
}

#[tokio::test]
async fn discovers_document_tools_without_granting_unconfirmed_mutation() {
    let stub = Stub::new(false);
    let app = fixture(&stub);
    let tools = body(
        app.clone()
            .oneshot(request(&stub, &rpc("tools/list", json!({}))))
            .await
            .unwrap(),
    )
    .await;
    let names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "agent_key_scope_revision",
            "publish_document",
            "update_document"
        ]
    );
    let response = app
        .oneshot(request(&stub, &publish("# Spec".into())))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
#[tokio::test]
async fn publishes_large_private_document_replays_and_updates_with_cas() {
    let stub = Stub::new(true);
    let app = fixture(&stub);
    let command = publish(format!(
        "# Design\n{}",
        "A detailed paragraph.\n".repeat(1000)
    ));
    let first = body(app.clone().oneshot(request(&stub, &command)).await.unwrap()).await;
    assert_eq!(first["result"]["isError"], false, "{first}");
    let document = first["result"]["structuredContent"]["document"].clone();
    assert_eq!(document["owner_subject"], "owner");
    assert_eq!(document["access"], "owner");
    let delivery = &first["result"]["structuredContent"]["deliverable"];
    assert_eq!(
        delivery["reference"]["resource"],
        json!({"kind":"document","id":document["id"],"revision":1})
    );
    assert_eq!(delivery["reference"]["sha256"], document["sha256"]);
    assert!(delivery["marker"]
        .as_str()
        .unwrap()
        .starts_with("<!--cma-deliverable:v1:"));
    assert_eq!(
        first["result"]["structuredContent"]["url"],
        format!(
            "https://cma.example/artifacts/{}",
            document["id"].as_str().unwrap()
        )
    );
    let retry = body(app.clone().oneshot(request(&stub, &command)).await.unwrap()).await;
    assert_eq!(retry, first);
    let update = rpc(
        "tools/call",
        json!({"name":"update_document","arguments":{
        "request_key":"revise-spec","document_id":document["id"],"expected_revision":1,"markdown":"# Revised spec"}}),
    );
    let updated = body(app.clone().oneshot(request(&stub, &update)).await.unwrap()).await;
    assert_eq!(
        updated["result"]["structuredContent"]["document"]["revision"],
        2
    );
    let forbidden = rpc(
        "tools/call",
        json!({"name":"publish_document","arguments":{
        "request_key":"forge-owner","title":"Title","markdown":"Source","owner_subject":"another-user"}}),
    );
    assert_eq!(
        body(app.oneshot(request(&stub, &forbidden)).await.unwrap()).await["error"]["code"],
        -32602
    );
    assert!(stub.proposals.lock().unwrap().is_empty());
}
