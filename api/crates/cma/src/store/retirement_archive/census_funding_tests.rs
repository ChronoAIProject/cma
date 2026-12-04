use super::*;
use layer2_core::sandbox::agent_io::{AgentCommandStore, BeginFundingAdmission};
use layer2_core::sandbox::store::SandboxStore;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn funding_attempts_preserve_owned_recovery_and_exclude_other_agents() {
    let (client, name, ordinary, record) =
        crate::store::agent_access_requests::tests::approved_fixture().await;
    let agent = ordinary
        .get_agent(&record.requester.agent_id)
        .await
        .unwrap()
        .unwrap();
    let parent = ordinary
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let input = crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request(
        &agent,
        &parent,
        "archive-funding",
    );
    let BeginFundingAdmission::Started(attempt) =
        ordinary.begin_funding_admission(&input).await.unwrap()
    else {
        panic!("expected a funding attempt");
    };
    ordinary
        .recover_funding_admission(&input, &attempt)
        .await
        .unwrap();
    let db = client.database(&name);
    let collection = crate::store::sandbox_mongo::AGENT_COMMAND_FUNDING_ATTEMPTS;
    let fixture = support::prepare_source(client, db.clone(), parent.id.as_str()).await;
    let expected = support::inventory(&db, &[collection, "agents"]).await;
    let mut unrelated = db
        .collection::<Document>(collection)
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    unrelated.insert("_id", "other-intent");
    unrelated.insert("agent_id", "agt_other");
    db.collection::<Document>(collection)
        .insert_one(unrelated)
        .await
        .unwrap();
    support::roundtrip(fixture, expected).await;
}
