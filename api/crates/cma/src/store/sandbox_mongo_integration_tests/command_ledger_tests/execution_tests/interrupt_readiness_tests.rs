use super::*;
use crate::store::agent_access_fixtures;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use layer2_core::sandbox::store::{
    AgentAdmissionStore, AgentStore, InMemorySandboxStore, SandboxStore, WorkspaceStore,
};

struct CountStanding(AtomicUsize);

#[async_trait::async_trait]
impl AccountStanding for CountStanding {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(false)
    }
}

#[tokio::test]
async fn ready_interrupt_uses_the_issuing_resource_read_before_claim() {
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = agent_access_fixtures::sandbox("interrupt");
    let workspace = agent_access_fixtures::workspace(&parent, "interrupt");
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let creation = store
        .admit_agent(agent_access_fixtures::admission(&workspace, "interrupt"))
        .await
        .unwrap();
    let mut agent = creation.creation().agent.clone();
    let previous = agent.revision;
    agent.status = AgentStatus::Working;
    agent.conversation.conversation_id = Some("control-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(previous, agent.clone()).await.unwrap();
    let mut request = live_request(&agent, &parent, "stop");
    request.response_id = None;
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    let command = request.record(1, 1, Some(1)).unwrap();
    let (mut execution, authority, _) = command_execution(
        &store,
        &agent,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        None,
        true,
    );
    let standing = Arc::new(CountStanding(0.into()));
    Arc::get_mut(&mut execution).unwrap().access = Arc::new(
        ResourceAccessService::new(store.clone(), authority)
            .with_account_standing(standing.clone()),
    );
    assert_eq!(
        execution.check_queued(&command).await,
        CommandReadiness::Ready
    );
    assert_eq!(
        standing.0.load(Ordering::SeqCst),
        1,
        "Stop reread account standing before claim"
    );
    let revision = agent.revision;
    agent.conversation.last_seq += 1;
    agent.conversation.active_turn = Some(2);
    agent.revision += 1;
    store.save_agent(revision, agent).await.unwrap();
    assert_eq!(
        execution.check_queued(&command).await,
        CommandReadiness::Reject(CommandFailureCode::TargetTurnChanged)
    );
}
