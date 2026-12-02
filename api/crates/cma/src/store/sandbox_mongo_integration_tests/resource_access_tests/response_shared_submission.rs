use super::*;
use futures_util::StreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{agent_io::AgentCommandWorker, AgentMessageAssembly},
};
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
