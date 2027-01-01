use std::{sync::Arc, time::Duration};

use cma_core_store::{
    agent_log_segments::TransactionLogError,
    conversation_admission::{
        delivers_interrupt, require_current, rules::*, runs_interrupt, sends_prompt,
        ConversationAuthority,
    },
    CoreStore,
};
use layer2_core::{
    agent_ownership::{Authority, OwnershipToken, HEARTBEAT_INTERVAL_MS, PROTOCOL_VERSION},
    resource_access::{
        CallerContext, MembershipError, OrganizationAuthority, OrganizationChoice,
        ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStore,
        ResourceAccessStoreError, ResourceLineage, ResourceShare, ResourceShareStore,
        ResourceTarget, ShareMutation, ShareMutationReceipt,
    },
    sandbox::{
        agent_io::{CommandClaim, CommandExecutionFence},
        binding::BindingConversationAuthority,
        store::{AgentConversationMutation, PageRequest, SandboxMutationGuard, SandboxStoreError},
        Agent, AgentListQuery, AgentLogKind, AgentOperationDelivery, AgentOperationIntent,
        AgentOperationKind, AgentOperationRecord, AgentStatus, OwnerSandboxQuery, Sandbox,
    },
    Authorization, Caller, Capability, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession,
};

use super::{
    agent_worktree_recovery::{workspace, worktree},
    command_row_authority::command,
    played_server::{self, page, refused, sent, take, Server},
    suggestion_context::finished_turn,
};

const NOW: &str = "2026-12-31T00:00:00Z";

#[test]
fn an_ended_fence_ends_the_write() {
    let hold = writer_fences_hold;
    assert!(hold(None, None, None));
    assert!(hold(Some(true), Some(true), Some(true)));
    assert!(!hold(Some(false), None, None));
    assert!(!hold(None, Some(false), None));
    assert!(!hold(None, None, Some(false)));
    assert!(!hold(Some(true), Some(true), Some(false)));
}

#[test]
fn a_claimed_prompt_waits_for_its_owner() {
    assert!(prompt_waits(true, true, Some(false)));
    assert!(!prompt_waits(true, true, Some(true)));
    assert!(!prompt_waits(true, true, None));
    assert!(!prompt_waits(false, true, Some(false)));
    assert!(!prompt_waits(true, false, Some(false)));
}

#[test]
fn the_access_is_read_for_a_guarded_command() {
    assert!(reads_access(true, true));
    assert!(!reads_access(true, false));
    assert!(!reads_access(false, true));
    assert!(!reads_access(false, false));
}

#[test]
fn the_guard_names_the_sandbox() {
    assert_eq!(admission_parent(true, Some(true)), ParentSource::Access);
    assert_eq!(admission_parent(true, Some(false)), ParentSource::Stored);
    assert_eq!(admission_parent(true, None), ParentSource::Stored);
    assert_eq!(admission_parent(false, Some(true)), ParentSource::Unguarded);
    assert_eq!(admission_parent(false, None), ParentSource::Unguarded);
}

#[test]
fn one_fence_proves_the_writer() {
    for claimed in [false, true] {
        for trigger in [false, true] {
            let proof = |settings, execution| writer_proof(settings, execution, claimed, trigger);
            assert_eq!(proof(true, false), WriterProof::Settings);
            assert_eq!(proof(true, true), WriterProof::Settings);
            assert_eq!(proof(false, true), WriterProof::Execution);
            let left = if claimed && !trigger {
                WriterProof::Policy
            } else {
                WriterProof::Checked
            };
            assert_eq!(proof(false, false), left);
        }
    }
}

#[test]
fn only_a_personal_sandbox_needs_no_fence() {
    assert!(policy_admits(None));
    assert!(policy_admits(Some(true)));
    assert!(!policy_admits(Some(false)));
}

fn delivery(operation: AgentOperationKind, state: AgentOperationDelivery) -> AgentLogKind {
    AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation,
        state,
    }
}

#[test]
fn only_the_dispatch_of_a_message_sends_a_prompt() {
    use AgentOperationDelivery::{DispatchFenced, WriteConfirmed};
    let sends = |logs| {
        let mut write = turn(&running_turn().0, &running_turn().1);
        write.agent_logs = logs;
        sends_prompt(&write)
    };
    let prompt = || delivery(AgentOperationKind::SendMessage, DispatchFenced);
    assert!(sends(vec![prompt()]));
    assert!(!sends(vec![]));
    assert!(!sends(vec![delivery(
        AgentOperationKind::Interrupt,
        DispatchFenced
    )]));
    assert!(!sends(vec![delivery(
        AgentOperationKind::SendMessage,
        WriteConfirmed
    )]));
    let first = AgentLogKind::AgentMessage {
        content: "output".into(),
    };
    assert!(!sends(vec![first, prompt()]));
}

#[test]
fn only_the_sole_delivery_of_an_interrupt_asks_no_payer() {
    use AgentOperationDelivery::{DispatchFenced, WriteConfirmed};
    let (agent, sandbox) = running_turn();
    let facts = |intent: Option<AgentOperationIntent>, logs| {
        let mut write = turn(&agent, &sandbox);
        let record = |intent| AgentOperationRecord::new(8, 4, 2, intent, NOW.into()).unwrap();
        write.agent.conversation.operation = intent.map(record);
        write.agent_logs = logs;
        (runs_interrupt(&write), delivers_interrupt(&write))
    };
    let stop = || Some(AgentOperationIntent::Interrupt);
    let message = || {
        Some(AgentOperationIntent::SendMessage {
            payload_sha256: "a".repeat(64),
        })
    };
    let stopping = |state| delivery(AgentOperationKind::Interrupt, state);
    for state in [DispatchFenced, WriteConfirmed] {
        assert_eq!(facts(stop(), vec![stopping(state)]), (Some(true), true));
    }
    let sole = || vec![stopping(WriteConfirmed)];
    assert_eq!(facts(message(), sole()), (Some(false), true));
    assert_eq!(facts(None, sole()), (None, true));
    let two = vec![stopping(DispatchFenced), stopping(WriteConfirmed)];
    let other = vec![delivery(AgentOperationKind::SendMessage, WriteConfirmed)];
    for logs in [two, other, vec![]] {
        assert_eq!(facts(stop(), logs), (Some(true), false));
    }

    assert!(!asks_payer(false, Some(true), true));
    assert!(asks_payer(false, Some(true), false));
    assert!(asks_payer(false, Some(false), true));
    assert!(asks_payer(false, None, true));
    // A claimed command asks its payer where it is bound.
    assert!(!asks_payer(true, None, false));
    assert!(!asks_payer(true, Some(true), true));
}

/// An Agent after a finished turn and its running Sandbox. The lock refuses a damaged Sandbox.
pub(super) fn running_turn() -> (Agent, Sandbox) {
    let (agent, mut sandbox, _) = finished_turn();
    sandbox.retired_at = None;
    sandbox.credential.delivered = false;
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.validate().unwrap();
    (agent, sandbox)
}

/// The Agent starts its next turn with a message of its owner.
fn turn(current: &Agent, parent: &Sandbox) -> AgentConversationMutation {
    let mut next = current.clone();
    next.transition(AgentStatus::Working, NOW.into(), None)
        .unwrap();
    let turn_sequence = current.conversation.last_seq + 1;
    next.conversation.active_turn = Some(turn_sequence);
    next.conversation.last_seq += 2;
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: Some(SandboxMutationGuard::capture(parent)),
        expected_agent_revision: current.revision,
        expected_last_seq: current.conversation.last_seq,
        runtime_generation: current.conversation.runtime_generation.unwrap(),
        agent: next,
        appended_at: NOW.into(),
        agent_logs: vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Run the next investigation.".into(),
            },
        ],
    }
}

fn claim() -> CommandClaim {
    let command = command();
    CommandClaim {
        agent_id: command.receipt.envelope.agent_id,
        command_id: command.receipt.envelope.command_id,
        holder: "worker".into(),
        fence: 1,
    }
}

/// The whole access to the Agent of this write, as its owner sees it.
fn access(agent: &Agent, sandbox: &Sandbox) -> ResourceAccessSnapshot {
    let mut workspace = workspace();
    workspace.id = agent.workspace_id.clone();
    workspace.sandbox_id = sandbox.id.clone();
    workspace.owner = sandbox.owner.clone();
    let mut worktree = worktree();
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = workspace.id.clone();
    worktree.sandbox_id = sandbox.id.clone();
    worktree.owner = sandbox.owner.clone();
    worktree.agent_id = Some(agent.id.clone());
    ResourceAccessSnapshot {
        lineage: ResourceLineage {
            sandbox: sandbox.clone(),
            workspace: Some(workspace),
            worktree: Some(worktree),
            agent: Some(agent.clone()),
        },
        policy: None,
        shares: vec![],
    }
}

/// A store that answers one access and nothing else.
struct OneAccess(ResourceAccessSnapshot);

#[async_trait::async_trait]
impl ResourceAccessStore for OneAccess {
    async fn organization_sandboxes(
        &self,
        _: &SubjectId,
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!("the owner is a person")
    }

    async fn shared_sandboxes(
        &self,
        _: &SubjectId,
        _: &[SubjectId],
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!("nothing is shared")
    }

    async fn organization_agents(
        &self,
        _: &SubjectId,
        _: &AgentListQuery,
        _: &PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        unreachable!("the owner is a person")
    }

    async fn resource_access_snapshot(
        &self,
        _: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        Ok(self.0.clone())
    }
}

#[async_trait::async_trait]
impl ResourceShareStore for OneAccess {
    async fn share_mutation_receipt(
        &self,
        _: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        unreachable!("nothing is shared")
    }

    async fn mutate_share(
        &self,
        _: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        unreachable!("nothing is shared")
    }

    async fn resource_share(
        &self,
        _: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        unreachable!("nothing is shared")
    }
}

#[async_trait::async_trait]
impl OrganizationAuthority for OneAccess {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        unreachable!("the owner is a person")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        unreachable!("the owner is a person")
    }
}

/// The fence of a command that the owner of this access may run.
async fn fence(access: ResourceAccessSnapshot) -> Arc<CommandExecutionFence> {
    let store = Arc::new(OneAccess(access));
    let service = ResourceAccessService::new(store.clone(), store);
    let rights = Authorization::new([Capability::UseOwnSandboxes]);
    let owner = Caller::new(SubjectId("owner".into()), rights);
    let command = command();
    let authorized =
        service.authorize_personal_command_execution(&owner, &command.receipt.envelope);
    authorized.await.unwrap().fence()
}

type Applied<T> = Result<T, TransactionLogError>;

/// The application of these tests. It reads `{"row": "sandbox"}` as its Sandbox.
struct Application {
    access: Option<ResourceAccessSnapshot>,
    binding: Option<SandboxStoreError>,
    /// What the payer answers. `Ok` holds a refusal of the store.
    credit: Option<Result<SandboxStoreError, &'static str>>,
    unreadable: bool,
    steps: std::sync::Mutex<Vec<String>>,
}

impl Application {
    fn step(&self, step: impl Into<String>) {
        self.steps.lock().unwrap().push(step.into());
    }
}

impl ConversationAuthority for Application {
    async fn read_access(
        &self,
        target: &ResourceTarget,
        _: &mut ClientSession,
    ) -> Result<Option<ResourceAccessSnapshot>, Error> {
        let agent_id = command().receipt.envelope.agent_id;
        assert_eq!(*target, ResourceTarget::Agent { agent_id });
        self.step("access");
        if self.unreadable {
            return Err(Error::custom("unreadable"));
        }
        Ok(self.access.clone())
    }

    async fn fence_binding(
        &self,
        proof: Option<&BindingConversationAuthority>,
        _: &mut ClientSession,
    ) -> Applied<()> {
        assert!(proof.is_none());
        self.step("binding");
        self.binding
            .clone()
            .map_or(Ok(()), |error| Err(error.into()))
    }

    async fn check_credit(&self, sandbox: &Sandbox, _: &mut ClientSession) -> Applied<()> {
        assert_eq!(sandbox.id, running_turn().1.id);
        self.step("payer");
        match self.credit.clone() {
            None => Ok(()),
            Some(Ok(refusal)) => Err(refusal.into()),
            Some(Err(text)) => Err(TransactionLogError::Driver(Error::custom(text))),
        }
    }

    async fn record_saved(
        &self,
        sandbox: &Sandbox,
        previous_revision: u64,
        _: &mut ClientSession,
    ) -> Applied<()> {
        assert_eq!(sandbox.id, running_turn().1.id);
        self.step(format!("saved after {previous_revision}"));
        Ok(())
    }

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        if row == &doc! {"row": "sandbox"} {
            return Ok(running_turn().1);
        }
        Err(SandboxStoreError::Corrupt("damaged row".into()))
    }

    fn is_personal(policy: &Document, sandbox: &Sandbox) -> Result<bool, SandboxStoreError> {
        assert_eq!(sandbox.id, running_turn().1.id);
        policy
            .get_bool("personal")
            .map_err(|_| SandboxStoreError::Corrupt("damaged policy".into()))
    }

    fn replacement_fields(_: &Sandbox) -> Result<Document, SandboxStoreError> {
        unreachable!("no recovery is paused")
    }
}

struct Fixture {
    core: CoreStore,
    client: mongodb::Client,
    server: Server,
    application: Application,
    agent: Agent,
    sandbox: Sandbox,
}

impl Fixture {
    async fn new() -> Self {
        let (agent, sandbox) = running_turn();
        let (client, server) = played_server::start().await;
        Self {
            core: CoreStore::new(client.database(played_server::DATABASE)),
            client,
            server,
            application: Application {
                access: None,
                binding: None,
                credit: None,
                unreadable: false,
                steps: Default::default(),
            },
            agent,
            sandbox,
        }
    }

    /// Admit this write while the server stores the Sandbox and this policy.
    async fn admit(
        &self,
        write: &AgentConversationMutation,
        policy: Option<Document>,
    ) -> &'static str {
        {
            let mut server = self.server.lock().unwrap();
            server.finds.clear();
            server.find("sandboxes", page(vec![doc! {"row": "sandbox"}]));
            server.find("resource_policies", page(policy.into_iter().collect()));
        }
        self.answer(write).await
    }

    async fn answer(&self, write: &AgentConversationMutation) -> &'static str {
        let mut session = self.client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let admitted =
            self.core
                .admit_conversation_write(&self.application, &self.agent, write, &mut session);
        let answer = admitted.await;
        let _ = session.abort_transaction().await;
        match answer {
            Ok(()) => "admitted",
            Err(TransactionLogError::Domain(SandboxStoreError::Conflict)) => "conflict",
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => "corrupt",
            Err(TransactionLogError::Domain(SandboxStoreError::CreditRestricted)) => "restricted",
            Err(TransactionLogError::Domain(error)) => panic!("{error:?}"),
            Err(TransactionLogError::Driver(_)) => "driver",
        }
    }

    fn steps(&self) -> Vec<String> {
        std::mem::take(&mut self.application.steps.lock().unwrap())
    }

    /// Ask for the last check of this write before its commit, and the commands that it sent.
    async fn last_check(&self, write: &AgentConversationMutation) -> (&'static str, usize) {
        let mut session = self.client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        // The driver sends an abort only after the transaction has sent a command.
        let rows = self.client.database(played_server::DATABASE);
        let rows = rows.collection::<Document>("sandboxes");
        rows.find_one(doc! {}).session(&mut session).await.unwrap();
        take(&self.server);
        let answer = match require_current(write, &mut session).await {
            Ok(()) => "current",
            Err(SandboxStoreError::Conflict) => "conflict",
            Err(SandboxStoreError::Unavailable(detail)) => {
                assert_eq!(detail, "prompt dispatch requires a renewed lease");
                "waits"
            }
            Err(error) => panic!("{error:?}"),
        };
        let aborts = take(&self.server);
        let aborts = aborts
            .iter()
            .filter(|command| command.contains_key("abortTransaction"));
        let aborts = aborts.count();
        let _ = session.abort_transaction().await;
        (answer, aborts)
    }
}

#[tokio::test]
async fn an_admitted_write_locks_its_sandbox() {
    let fixture = Fixture::new().await;
    let write = turn(&fixture.agent, &fixture.sandbox);
    assert_eq!(fixture.admit(&write, None).await, "admitted");
    let revision = fixture.sandbox.revision;
    let saved = format!("saved after {revision}");
    assert_eq!(fixture.steps(), ["payer".to_owned(), saved]);
    let commands = take(&fixture.server);
    let locks = commands
        .iter()
        .filter_map(|command| command.get_array("updates").ok());
    let locks: Vec<_> = locks
        .flatten()
        .filter_map(|lock| lock.as_document())
        .collect();
    assert_eq!(locks.len(), 1);
    let filter = format!("{:?}", locks[0].get_document("q").unwrap());
    assert!(filter.contains(fixture.sandbox.id.as_str()));
    assert!(filter.contains(&format!("Int64({revision})")));
    let counted = doc! {"$inc": {"agent_conversation_admission_fence": 1_i64}};
    assert_eq!(locks[0].get_document("u").unwrap(), &counted);

    // Another writer changed the Sandbox after it was read.
    fixture.server.lock().unwrap().unmatched = Some("sandboxes");
    assert_eq!(fixture.admit(&write, None).await, "conflict");
    assert_eq!(fixture.steps(), ["payer"]);
    fixture.server.lock().unwrap().unmatched = None;
    fixture.server.lock().unwrap().updates.push_back(refused());
    assert_eq!(fixture.admit(&write, None).await, "driver");
}

#[tokio::test]
async fn a_refused_payer_ends_the_write_before_its_lock() {
    let mut fixture = Fixture::new().await;
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    for (answer, refusal) in [
        (Ok(SandboxStoreError::CreditRestricted), "restricted"),
        (Err("standing is unreadable"), "driver"),
    ] {
        fixture.application.credit = Some(answer);
        assert_eq!(fixture.admit(&write, None).await, refusal);
        assert_eq!(fixture.steps(), ["payer"]);
        let commands = take(&fixture.server);
        let locks = |command: &Document| command.contains_key("update");
        assert!(!commands.iter().any(locks), "{commands:?}");
    }
    // A claimed command has asked its payer where it was bound.
    write.command_claim = Some(claim());
    assert_eq!(fixture.admit(&write, None).await, "admitted");
    assert_eq!(fixture.steps().len(), 1);
}

#[tokio::test]
async fn a_write_without_a_guard_reads_no_sandbox() {
    let fixture = Fixture::new().await;
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    write.admission_guard = None;
    assert_eq!(fixture.admit(&write, None).await, "conflict");
    // Output of the running Agent needs no admission.
    let mut output = write.clone();
    output.agent = fixture.agent.clone();
    output.agent.revision += 1;
    output.agent.conversation.last_seq += 1;
    output.agent.updated_at = NOW.into();
    output.agent_logs = vec![AgentLogKind::AgentMessage {
        content: "Recorded output.".into(),
    }];
    assert_eq!(fixture.admit(&output, None).await, "admitted");
    assert!(fixture.steps().is_empty());
    assert!(!sent(&fixture.server)
        .iter()
        .any(|command| command.contains("sandboxes")));
}

#[tokio::test]
async fn a_guard_needs_its_stored_sandbox() {
    let fixture = Fixture::new().await;
    let write = turn(&fixture.agent, &fixture.sandbox);
    assert_eq!(fixture.answer(&write).await, "conflict");
    let found = |row| fixture.server.lock().unwrap().find("sandboxes", row);
    found(page(vec![doc! {"row": "damaged"}]));
    assert_eq!(fixture.answer(&write).await, "corrupt");
    found(refused());
    assert_eq!(fixture.answer(&write).await, "driver");
    assert!(fixture.steps().is_empty());
}

#[tokio::test]
async fn a_command_without_a_fence_needs_a_personal_sandbox() {
    let fixture = Fixture::new().await;
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    write.command_claim = Some(claim());
    for (policy, answer) in [
        (None, "admitted"),
        (Some(doc! {"personal": true}), "admitted"),
        (Some(doc! {"personal": false}), "conflict"),
        (Some(doc! {"row": "damaged"}), "corrupt"),
    ] {
        assert_eq!(fixture.admit(&write, policy).await, answer);
        assert_eq!(fixture.steps().len(), usize::from(answer == "admitted"));
    }
    // A write without a command asks for no policy.
    write.command_claim = None;
    take(&fixture.server);
    assert_eq!(fixture.admit(&write, None).await, "admitted");
    assert!(!sent(&fixture.server)
        .iter()
        .any(|command| command.contains("resource_policies")));
}

#[tokio::test]
async fn a_fenced_command_needs_the_same_access_again() {
    let mut fixture = Fixture::new().await;
    let current = access(&fixture.agent, &fixture.sandbox);
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    write.command_claim = Some(claim());
    write.execution_fence = Some(fence(current.clone()).await);
    let saved = format!("saved after {}", fixture.sandbox.revision);

    // The Sandbox of the access is used, so its own row is not read.
    fixture.application.access = Some(current.clone());
    assert_eq!(fixture.admit(&write, None).await, "admitted");
    assert_eq!(fixture.steps(), ["access", "binding", saved.as_str()]);
    assert!(!sent(&fixture.server)
        .iter()
        .any(|command| command == "find sandboxes"));

    // The Workspace was created again after the command was authorized.
    let mut moved = current.clone();
    moved.lineage.workspace.as_mut().unwrap().created_at = "2026-12-30T00:00:00Z".into();
    for changed in [Some(moved), None] {
        fixture.application.access = changed;
        assert_eq!(fixture.admit(&write, None).await, "conflict");
        assert_eq!(fixture.steps(), ["access", "binding"]);
    }

    fixture.application.access = Some(current);
    fixture.application.binding = Some(SandboxStoreError::Conflict);
    assert_eq!(fixture.admit(&write, None).await, "conflict");
    assert_eq!(fixture.steps(), ["access", "binding"]);
    fixture.application.unreadable = true;
    assert_eq!(fixture.admit(&write, None).await, "driver");
    assert_eq!(fixture.steps(), ["access"]);
}

#[tokio::test]
async fn an_ended_fence_ends_the_transaction() {
    let fixture = Fixture::new().await;
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    write.command_claim = Some(claim());
    assert_eq!(fixture.last_check(&write).await, ("current", 0));
    write.execution_fence = Some(fence(access(&fixture.agent, &fixture.sandbox)).await);
    assert_eq!(fixture.last_check(&write).await, ("current", 0));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
    assert_eq!(fixture.last_check(&write).await, ("conflict", 1));
}

#[tokio::test]
async fn a_prompt_is_not_sent_by_an_ending_owner() {
    let fixture = Fixture::new().await;
    let mut write = turn(&fixture.agent, &fixture.sandbox);
    write.command_claim = Some(claim());
    let sent = AgentOperationDelivery::DispatchFenced;
    write.agent_logs = vec![delivery(AgentOperationKind::SendMessage, sent)];
    let owned_for = |seconds| {
        let token = OwnershipToken {
            agent_id: fixture.agent.id.clone(),
            instance_id: "93111111-1111-4111-8111-111111111111".into(),
            epoch: 2,
            protocol: PROTOCOL_VERSION,
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        Authority::new(token, deadline)
    };
    let heartbeat = HEARTBEAT_INTERVAL_MS / 1_000;
    let long = owned_for(heartbeat + 60)
        .run(fixture.last_check(&write))
        .await;
    assert_eq!(long.unwrap(), ("current", 0));
    let short = owned_for(heartbeat).run(fixture.last_check(&write)).await;
    assert_eq!(short.unwrap(), ("waits", 1));
    assert_eq!(fixture.last_check(&write).await, ("current", 0));
    write.command_claim = None;
    let unclaimed = owned_for(heartbeat).run(fixture.last_check(&write)).await;
    assert_eq!(unclaimed.unwrap(), ("current", 0));
}
