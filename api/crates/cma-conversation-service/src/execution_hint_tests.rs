//! The two places where a waiting command asks for the runtime's own answer.
use std::sync::Mutex;

use layer2_core::profiles::InMemoryProfileStore;
use layer2_core::resource_access::{
    CallerContext, MembershipError, OrganizationAuthority, OrganizationChoice,
};
use layer2_core::sandbox::{
    AgentOperationDelivery, AgentOperationIntent, AgentOperationRecord, AgentRuntimeConnection,
    AgentRuntimeError, AgentRuntimeRegistry, AgentRuntimeTarget, AgentService,
    FixedSandboxCredentialPrerequisite, InMemorySandboxStore, SandboxPolicy, SandboxService,
    WorkspaceService,
};
use layer2_core::{Caller, PlatformDefaults};

use super::*;

#[derive(Default)]
struct Asked(Mutex<Vec<AgentId>>);

impl Asked {
    fn take(&self) -> Vec<AgentId> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for Asked {
    fn report_unclear_send(&self, agent_id: &AgentId) {
        self.0.lock().unwrap().push(agent_id.clone());
    }

    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        panic!("a hint resolves no runtime")
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        panic!("a hint retires no runtime")
    }
}

struct NoAuthority;

#[async_trait::async_trait]
impl AgentCommandAuthorizer for NoAuthority {
    async fn authorize_command(
        &self,
        _: &AgentCommandEnvelope,
    ) -> Result<Caller, CommandAuthorizationError> {
        panic!("a hint needs no authority")
    }
}

#[async_trait::async_trait]
impl OrganizationAuthority for NoAuthority {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("a hint needs no organization")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("a hint needs no organization")
    }
}

fn service() -> (ResourceCommandExecution, Arc<Asked>) {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let asked = Arc::new(Asked::default());
    let context = AgentContextService::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        AgentService::new(
            store.clone(),
            profiles.clone(),
            asked.clone(),
            RuntimeCapabilities::default(),
        ),
        profiles,
        Arc::new(PlatformDefaults::default()),
    );
    let execution = ResourceCommandExecution {
        source_guard: None,
        authority: Arc::new(NoAuthority),
        access: Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(NoAuthority),
        )),
        store: store.clone(),
        operations: AgentOperationService::new(store, asked.clone()),
        context,
    };
    (execution, asked)
}

const STATES: [(AgentOperationDelivery, bool); 6] = [
    (AgentOperationDelivery::DispatchFenced, false),
    (AgentOperationDelivery::WriteConfirmed, false),
    (AgentOperationDelivery::ExecutionObserved, false),
    (AgentOperationDelivery::PreWriteFailed, false),
    (AgentOperationDelivery::RecoveryRequired, true),
    (AgentOperationDelivery::RuntimeLost, false),
];

#[test]
fn only_a_waiting_stop_asks_about_the_send_before_it() {
    let (execution, asked) = service();
    let mut agent = ready_agent(&active_sandbox());
    let stop = admitted(&agent, AgentCommand::Interrupt, Some(1));
    let message = admitted(&agent, AgentCommand::message("follow-up"), None);

    execution.ask_for_blocked_stop(&agent, &stop);
    assert!(asked.take().is_empty(), "an Agent without a send");
    for (state, unclear) in STATES {
        let mut send = AgentOperationRecord::new(
            1,
            1,
            1,
            AgentOperationIntent::send_message("first"),
            NOW.into(),
        )
        .unwrap();
        send.state = state;
        agent.conversation.operation = Some(send);
        execution.ask_for_blocked_stop(&agent, &message);
        assert!(asked.take().is_empty(), "a message behind {state:?}");
        execution.ask_for_blocked_stop(&agent, &stop);
        let expected = if unclear {
            vec![agent.id.clone()]
        } else {
            vec![]
        };
        assert_eq!(asked.take(), expected, "a Stop behind {state:?}");
    }
}

#[test]
fn a_copied_result_asks_only_when_the_send_is_unclear() {
    let (execution, asked) = service();
    let agent = ready_agent(&active_sandbox());
    let mut command = admitted(&agent, AgentCommand::message("first"), None);

    execution.result_copied(&command);
    assert!(asked.take().is_empty(), "a command without a result");
    for (delivery, unclear) in STATES {
        command.work.observation = Some(CommandObservation {
            event_cursor: 1,
            delivery,
        });
        execution.result_copied(&command);
        let expected = if unclear {
            vec![agent.id.clone()]
        } else {
            vec![]
        };
        assert_eq!(asked.take(), expected, "a copied {delivery:?}");
    }
}
