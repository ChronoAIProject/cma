use cma_core_store::command_reconcile_heads::read;
use layer2_core::{sandbox::agent_io::CommandLedgerError, AgentId};
use mongodb::{bson::Document, Client};

#[tokio::test]
async fn empty_and_oversized_head_requests_need_no_database() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=10")
        .await
        .unwrap();
    let agents = client.database("fixture").collection::<Document>("agents");
    assert!(read(&agents, &[], 1).await.unwrap().is_empty());

    let ids = vec![AgentId("agt_hint".into()); 51];
    let result = read(&agents, &ids, 1).await;
    assert_eq!(
        result.unwrap_err().code(),
        CommandLedgerError::Invalid.code()
    );
}
