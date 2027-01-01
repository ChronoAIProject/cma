use super::*;
use crate::store::agent_commands::worker::Change;
use crate::store::agent_log_segments::{command_worker, transaction_scope::TransactionScope};
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_conversation_service::agent_command_worker::{AgentCommandExecution, AgentCommandWorker};

// Require a fresh authorization at execution, as when a readiness
// authorization expires while the command is being claimed.
struct Revalidate(Arc<crate::commands::ResourceCommandExecution>);

#[async_trait::async_trait]
impl AgentCommandExecution for Revalidate {
    async fn check_queued(&self, _: &AdmittedAgentCommand) -> CommandReadiness {
        CommandReadiness::Ready
    }

    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        panic!("an active Agent does not require preparation")
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        assert!(command.work.lease.is_some());
        self.0.execute(command).await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn transient_authorization_before_and_after_claim_preserves_the_same_prompt() {
    let (client, name) = database("authorization_retry").await;
    let (store, agent, parent, execution, authority, sends) = composed(&client, &name).await;
    let original = store
        .receiver_fixture_message(&agent, &parent, "retry")
        .await;
    let id = &original.receipt.envelope.command_id;
    let allowed = std::mem::replace(
        &mut *authority.0.lock().unwrap(),
        Err(CommandAuthorizationError::Unavailable),
    );
    let worker =
        AgentCommandWorker::new(store.clone(), execution.clone(), "worker".into()).unwrap();
    assert!(!worker.run_scheduled(id).await.unwrap().is_zero());
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), original);
    let recheck = AgentCommandWorker::new(
        store.clone(),
        Arc::new(Revalidate(execution)),
        "recheck".into(),
    )
    .unwrap();
    recheck.run_scheduled(id).await.unwrap();
    let released = store.get_command(id).await.unwrap().unwrap();
    assert!(released.revision > original.revision);
    assert_eq!(released.receipt, original.receipt);
    assert_eq!(released.status, AgentResponseStatus::Queued);
    assert!(released.work.lease.is_none() && released.work.dispatch.is_none());
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    *authority.0.lock().unwrap() = allowed;
    worker.run_scheduled(id).await.unwrap();
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.get_command(id).await.unwrap().unwrap().status,
        AgentResponseStatus::InProgress
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn aborted_release_recovers_the_prompt_after_the_original_claim_expires() {
    let (client, name) = database("aborted_command_release").await;
    let (store, agent, parent, execution, _, sends) = composed(&client, &name).await;
    let admitted_at = SystemTime::now() - Duration::from_secs(31);
    let mut request = live_request(&agent, &parent, "rollback");
    request.admitted_at = layer2_core::rfc3339_at(admitted_at);
    request.queue_deadline = layer2_core::rfc3339_at(admitted_at + Duration::from_secs(300));
    let old = claim_request(&agent, "old", &request.admitted_at);
    store.reserve_command(request).await.unwrap();
    let original = store
        .claim_next_command(old.clone())
        .await
        .unwrap()
        .unwrap();
    let id = &original.receipt.envelope.command_id;
    let claim = original.work.lease.as_ref().unwrap().claim.clone();
    let change = Change::Release {
        claim: claim.clone(),
        now: old.now,
    };
    let mut session = client.start_session().await.unwrap();
    let mut transaction = TransactionScope::start(&mut session).await.unwrap();
    let ((released, _), _) = command_worker::worker(&store, &change, &mut transaction)
        .await
        .unwrap();
    assert!(released.unwrap().work.lease.is_none());
    transaction.release().abort_transaction().await.unwrap();
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), original);
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    let worker = AgentCommandWorker::new(store.clone(), execution, "successor".into()).unwrap();
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        store
            .release_command_claim(&claim, layer2_core::now_rfc3339())
            .await,
        Err(CommandLedgerError::StaleClaim)
    );
    let current = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(current.receipt, original.receipt);
    assert_eq!(current.status, AgentResponseStatus::InProgress);
    client.database(&name).drop().await.unwrap();
}
