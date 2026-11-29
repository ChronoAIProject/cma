use super::*;
use crate::store::agent_commands::{reconcile, reconcile_readback};
use std::io::{self, Write};
use tracing::instrument::WithSubscriber;

#[derive(Clone, Default)]
struct SettlementLog(Arc<Mutex<Vec<u8>>>);

impl Write for SettlementLog {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SettlementLog {
    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + 'static {
        let output = self.clone();
        tracing_subscriber::fmt()
            .json()
            .with_writer(move || output.clone())
            .finish()
    }

    fn settlements(&self) -> Vec<serde_json::Value> {
        let bytes = self.0.lock().unwrap();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["fields"].clone())
            .filter(|fields| fields["event"] == "agent_command_reconciliation_settled")
            .collect()
    }

    fn assert_readback(&self, id: &AgentCommandId, attempt: usize) {
        let rows = self.settlements();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["command_id"], id.as_str());
        assert_eq!(rows[0]["transaction_attempt"], attempt);
        assert_eq!(rows[0]["status"], "Completed");
        assert_eq!(rows[0]["confirmation"], "majority_readback");
        assert_eq!(rows[0]["attempt_outcome"], "commit_unknown");
    }
}

#[tokio::test]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn lost_commit_acknowledgement_logs_durable_settlement() {
    let (client, app, name) = fault_client().await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    publish_terminal(&store, &agent, &command).await;
    let id = &command.receipt.envelope.command_id;
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint":"failCommand", "mode":{"times":5},
            "data":{"failCommands":["commitTransaction"],"appName":&app,
                "writeConcernError":{"code":50,"codeName":"MaxTimeMSExpired","errmsg":"test"}},
        })
        .await
        .unwrap();
    let log = SettlementLog::default();
    let result = store
        .reconcile_command(id)
        .with_subscriber(log.subscriber())
        .await;
    admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert_eq!(result, Err(CommandLedgerError::Unavailable));
    let durable = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(durable.status, AgentResponseStatus::Completed);
    assert_eq!(durable.work.dispatch, command.work.dispatch);
    log.assert_readback(id, 1);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn only_terminal_readback_logs_and_peer_settlement_keeps_unknown_attribution() {
    let (client, name) = database("reconcile_peer_readback").await;
    let (store, agent, command, _) = working(&client, &name, 40, false).await;
    publish_terminal(&store, &agent, &command).await;
    let id = &command.receipt.envelope.command_id;
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let expected = reconcile::apply(&store, id, &mut session).await.unwrap();
    assert_eq!(expected.status, AgentResponseStatus::Completed);
    let operation_time = session.operation_time();
    session.abort_guarded().await.unwrap();

    let log = SettlementLog::default();
    reconcile_readback::observe(&store, &expected, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    let mut missing = expected.clone();
    missing.receipt.envelope.command_id = AgentCommandId::generate();
    reconcile_readback::observe(&store, &missing, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    assert!(log.settlements().is_empty());

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let durable = peer.reconcile_command(id).await.unwrap();
    assert_eq!(durable.status, AgentResponseStatus::Completed);
    assert_eq!(durable.work.dispatch, command.work.dispatch);
    reconcile_readback::observe(&store, &expected, 3, operation_time)
        .with_subscriber(log.subscriber())
        .await;
    log.assert_readback(id, 3);
    client.database(&name).drop().await.unwrap();
}
