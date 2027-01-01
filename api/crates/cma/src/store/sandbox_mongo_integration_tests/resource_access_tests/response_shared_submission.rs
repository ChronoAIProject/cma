use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use futures_util::StreamExt;
use layer2_core::{ids::AgentCommandId, sandbox::agent_io::AgentMessageAssembly};
use layer3_adapter::{
    ContentBlock, ContentChunk, ConversationUpdate, MessageId, PromptIdentity, PromptResponse,
    RuntimeOutputReceipt, RuntimeOutputSource, SessionUpdate, TurnStopReason,
};
use std::sync::atomic::AtomicUsize;

pub(super) async fn submission_fixture() -> (Fixture, Arc<AgentCommandWorker>, Arc<AtomicUsize>) {
    use crate::store::{
        sandbox_maintenance::mongo_integration_tests::active_sandbox,
        sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::fixture_command_execution,
    };

    let meter = Arc::new(meter::Meter::default());
    let mongo = meter.client().await;
    let name = format!("observation_submit_{}", uuid::Uuid::new_v4().simple());
    crate::store::migrations::prepare_bindings_for_test(&mongo.database(&name)).await;
    let (store, target) =
        fixture_with_sandbox(&mongo, &name, active_sandbox("sbx_observation_submit")).await;
    let agent = store
        .resource_access_snapshot(&target)
        .await
        .unwrap()
        .lineage
        .agent
        .unwrap();
    let store = Arc::new(
        store
            .prepare_bounded_admission(std::slice::from_ref(&agent.id))
            .await
            .unwrap(),
    );
    let (execution, sends) = fixture_command_execution(&store, &agent);
    let f = Fixture {
        store: (*store).clone(),
        client: mongo,
        name,
        agent,
        meter,
        response_read_standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
    };
    let worker =
        AgentCommandWorker::new(store, execution, "observation-submit-worker".into()).unwrap();
    (f, worker, sends)
}

pub(super) async fn assert_submit_ok(response: reqwest::Response) -> reqwest::Response {
    let status = response.status();
    if status != reqwest::StatusCode::OK {
        let problem = response.json::<Value>().await.unwrap();
        let code = problem["error"]["code"]
            .as_str()
            .or_else(|| problem["code"].as_str())
            .unwrap_or("unknown problem");
        panic!("response submission returned {status}: {code}");
    }
    response
}

pub(super) async fn complete_turn(
    f: &Fixture,
    owner: &Server,
    worker: &AgentCommandWorker,
    command_id: &str,
    response_id: &str,
    response: reqwest::Response,
    runtime_output: &mut RuntimeOutputSource,
) {
    worker
        .run_one(&AgentCommandId(command_id.into()))
        .await
        .unwrap();
    let active = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    let generation = active.conversation.runtime_generation.unwrap();
    let native = active.conversation.conversation_id.as_deref().unwrap();
    let mut assembly = AgentMessageAssembly::default();
    owner
        .updates
        .record_update(
            &f.agent.id,
            generation,
            &mut assembly,
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from("Fixture answer"))
                    .message_id(MessageId::new("fixture-answer")),
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let (acks, _receiver) = tokio::sync::mpsc::channel(1);
    owner
        .updates
        .record_update(
            &f.agent.id,
            generation,
            &mut assembly,
            &ConversationUpdate::RuntimeOutput {
                receipt: RuntimeOutputReceipt::new(runtime_output.clone(), acks),
                update: Some(
                    Box::new(ConversationUpdate::TurnEndedForPrompt {
                        prompt_id: PromptIdentity::new(
                            native,
                            generation,
                            active.conversation.active_turn.unwrap(),
                        ),
                        response: PromptResponse::new(TurnStopReason::EndTurn),
                    })
                    .into(),
                ),
            },
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    runtime_output.cursor += 1;
    let mut stream = response.bytes_stream();
    let wire = tokio::time::timeout(Duration::from_secs(10), async {
        let mut wire = Vec::new();
        while let Some(chunk) = stream.next().await {
            wire.extend_from_slice(&chunk.unwrap());
        }
        String::from_utf8(wire).unwrap()
    })
    .await
    .expect("command response reached its terminal event");
    let frames = events(wire.as_bytes());
    let terminal: Vec<_> = frames
        .iter()
        .filter(|event| event["type"] == "response.completed")
        .collect();
    let evidence: Vec<_> = frames
        .iter()
        .map(|event| (&event["type"], &event["code"]))
        .collect();
    assert_eq!(terminal.len(), 1, "{evidence:?}");
    assert_eq!(terminal[0]["response"]["id"], response_id);
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn receipt_only_agent_post_through_peer_preserves_one_input_and_independent_observation() {
    let (f, _, _) = submission_fixture().await;
    let replicas = servers(&f).await;
    let owner = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let peer = replicas
        .iter()
        .find(|r| r.coordinator.instance_id != owner.authority.token.instance_id)
        .unwrap();
    let path = format!("/api/v2/agents/{}/responses", f.agent.id);
    let client = client();
    let post = |suffix: &str| {
        client
            .post(format!("{}{path}{suffix}", peer.address))
            .bearer_auth(format!("observer:{}", f.agent.owner))
            .header("idempotency-key", "original-input")
            .json(&serde_json::json!({"stream":true,"input":"synthetic successor"}))
    };
    let accepted = post("")
        .header("prefer", "return=minimal")
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), reqwest::StatusCode::NO_CONTENT);
    assert_eq!(accepted.headers()["preference-applied"], "return=minimal");
    let ids = accepted.headers().clone();
    assert!(accepted.bytes().await.unwrap().is_empty());
    let lookup = post("/receipt").send().await.unwrap();
    assert_eq!(lookup.status(), reqwest::StatusCode::OK);
    let saved = lookup.json::<Value>().await.unwrap();
    for (name, field) in [
        ("x-cma-command-id", "command_id"),
        ("x-cma-response-id", "response_id"),
    ] {
        assert_eq!(saved["receipt"][field], ids[name].to_str().unwrap());
    }
    let events = format!(
        "/api/v2/responses/{}/events",
        ids["x-cma-response-id"].to_str().unwrap()
    );
    let observed = request(&client, &f, peer, &events).send().await.unwrap();
    assert_eq!(observed.status(), reqwest::StatusCode::OK);
    assert_eq!(observed.headers()["content-type"], "text/event-stream");
    assert_eq!(
        observed.headers()["x-cma-command-id"],
        ids["x-cma-command-id"]
    );
    drop(observed);
    assert_eq!(
        f.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    drop(replicas);
    f.close().await;
}
