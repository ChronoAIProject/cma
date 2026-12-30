use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{CommandRevivalStore, SandboxLifecycleCommandResult};
use layer2_core::sandbox::SandboxLifecycleCommandDisposition;

#[path = "command_revival_tests/expiry.rs"]
mod expiry;
#[path = "command_revival_tests/rollback.rs"]
mod rollback;
#[path = "command_revival_tests/starting.rs"]
mod starting;

struct Fixture {
    store: Arc<MongoSandboxStore>,
    agent: Agent,
    parent: Sandbox,
    command: AdmittedAgentCommand,
    execution: Arc<crate::commands::ResourceCommandExecution>,
    sends: Arc<AtomicUsize>,
}

impl Fixture {
    async fn new(client: &Client, name: &str) -> Self {
        Self::with_budget(client, name, false).await
    }

    async fn with_budget(client: &Client, name: &str, budget: bool) -> Self {
        let (store, mut agent, mut parent, execution, _, sends) = composed(client, name).await;
        if budget {
            super::super::budget_tests::configure_metered(&store, &agent.owner).await;
            agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        }
        grant(&store, &parent).await;
        let claimed = admit_shared(&store, &agent, &parent).await;
        store
            .release_command_claim(
                &claimed.work.lease.as_ref().unwrap().claim,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        let command = store
            .get_command(&claimed.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        let revision = parent.revision;
        let retained = crate::store::sandbox_mongo_integration_tests::released_runtime_revival_tests::paused_retained_sandbox(parent.id.as_str());
        parent.status = SandboxStatus::Paused;
        parent.runtime = None;
        parent.work = SandboxWorkState::settled(NOW.into());
        parent.lifecycle.home = retained.lifecycle.home;
        parent.lifecycle.suspended_runtime = retained.lifecycle.suspended_runtime;
        parent.lifecycle.home_recovery = retained.lifecycle.home_recovery;
        parent.revision += 1;
        parent.validate().unwrap();
        store.save_sandbox(revision, parent.clone()).await.unwrap();
        Self {
            store,
            agent,
            parent,
            command,
            execution,
            sends,
        }
    }

    async fn proof(&self, lifetime: Duration) -> Arc<CommandRevivalAuthorization> {
        ResourceAccessService::new(self.store.clone(), Arc::new(Membership(lifetime)))
            .authorize_command_revival(&context(), "fixture-credential", &self.command)
            .await
            .unwrap()
    }

    fn mutation(&self, proof: Arc<CommandRevivalAuthorization>) -> SandboxTransaction {
        let mut next = self.parent.clone();
        let event_at = layer2_core::now_rfc3339();
        let admitted_at_ms =
            i64::try_from(layer2_core::seconds_from_rfc3339(&event_at).unwrap()).unwrap() * 1_000;
        let lease = ActiveOpLease::successor(
            self.parent.operation_lease(),
            format!(
                "{}:command-revival:{}",
                self.parent.id, self.parent.revision
            ),
            MajorOpKind::ReviveSandbox,
            "unclaimed".into(),
            admitted_at_ms,
        )
        .unwrap();
        next.begin_revive(event_at.clone(), lease).unwrap();
        next.lifecycle.runtime_generation_high_water += 1;
        SandboxTransaction::SaveSandboxAndAppend {
            command_revival: Some(proof),
            released_runtime: None,
            expected_revision: self.parent.revision,
            sandbox: Box::new(next),
            event_at,
            event: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Paused,
                to: SandboxStatus::Reviving,
            },
        }
    }

    async fn documents(&self) -> (Option<Document>, Option<Document>, Vec<SandboxEvent>) {
        (
            self.store
                .sandboxes
                .find_one(doc! {"_id":self.parent.id.as_str()})
                .await
                .unwrap(),
            self.store
                .agent_commands
                .find_one(doc! {"_id":self.command.receipt.envelope.command_id.as_str()})
                .await
                .unwrap(),
            self.store
                .sandbox_events(&self.parent.id, 0, 100)
                .await
                .unwrap(),
        )
    }
}

struct ResourceAuthority {
    paused: bool,
    checks: AtomicUsize,
}
#[async_trait::async_trait]
impl AgentCommandAuthorizer for ResourceAuthority {
    async fn authorize_command(
        &self,
        _: &AgentCommandEnvelope,
    ) -> Result<Caller, CommandAuthorizationError> {
        Err(CommandAuthorizationError::Revoked) // personal compatibility is unavailable to this shared actor
    }
    async fn authorize_resource_command(
        &self,
        access: &ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceCommandAuthorizationError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        Ok(access
            .authorize_command_execution(&context(), "fixture-credential", envelope)
            .await?)
    }
    async fn authorize_queued_command(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<QueuedCommandAuthorization, ResourceCommandAuthorizationError> {
        if self.paused {
            self.authorize_command_revival(access, command)
                .await
                .map(QueuedCommandAuthorization::Revive)
        } else {
            self.authorize_resource_command(access, &command.receipt.envelope)
                .await
                .map(QueuedCommandAuthorization::Execute)
        }
    }
    async fn authorize_command_revival(
        &self,
        access: &ResourceAccessService,
        command: &AdmittedAgentCommand,
    ) -> Result<Arc<CommandRevivalAuthorization>, ResourceCommandAuthorizationError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        Ok(access
            .authorize_command_revival(&context(), "fixture-credential", command)
            .await?)
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn production_shared_preparation_revives_once_without_sending_or_rewriting_command() {
    crate::dependency_test_support::on_test_stack(|| run_shared_revival(false));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn operator_stop_keeps_admitted_command_revival_exactly_once() {
    crate::dependency_test_support::on_test_stack(|| run_shared_revival(true));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
fn revive_rollback_reconciles_ambiguous_commit_under_successor_custody() {
    crate::dependency_test_support::on_test_stack(|| async {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let name = format!("cma_revive_rollback_{}", uuid::Uuid::new_v4().simple());
        let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let client = Client::with_options(options).unwrap();
        let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
        run_shared_revival_on(&client, &name, false, Some(&admin)).await;
    });
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn message_revive_commits_the_routed_owner_without_a_second_claim() {
    let (client, name) = database("command_revival_owner").await;
    let mut fixture = Fixture::new(&client, &name).await;
    let revision = fixture.agent.revision;
    fixture.agent.status = AgentStatus::Paused;
    fixture.agent.revision += 1;
    fixture
        .store
        .save_agent(revision, fixture.agent.clone())
        .await
        .unwrap();
    let store = &fixture.store;
    let before = fixture.documents().await;
    let stale = fixture.mutation(fixture.proof(MAX_MEMBERSHIP_AGE).await);
    store.install_sandbox_admission_routing_fixture().unwrap();
    assert_eq!(store.commit(stale).await, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.documents().await, before);
    let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
    let SandboxLifecycleCommandResult::Accepted(result) =
        store.schedule_command_revival(proof).await.unwrap()
    else {
        panic!("a paused agent must schedule one revive");
    };
    let stored = store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    let lease = stored.in_flight_operation().unwrap();
    let committed = fixture.documents().await;
    let replay = store
        .schedule_command_revival(fixture.proof(MAX_MEMBERSHIP_AGE).await)
        .await
        .unwrap();
    assert!(
        matches!(replay, SandboxLifecycleCommandResult::Accepted(ref outcome)
        if outcome.disposition == SandboxLifecycleCommandDisposition::AlreadyScheduled)
    );
    assert_eq!(fixture.documents().await, committed);
    let (parent, command, _) = committed;
    client.database(&name).drop().await.unwrap();
    assert_eq!(result.sandbox, stored);
    assert_eq!(lease.owner_member, "fixture-member");
    assert_eq!(lease.op_fence, 1);
    assert_eq!(
        parent
            .unwrap()
            .get_document("op_lease")
            .unwrap()
            .get_str("owner_member")
            .unwrap(),
        "fixture-member"
    );
    assert_eq!(
        command
            .unwrap()
            .get_document("revive_operation")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        1
    );
}

async fn run_shared_revival(stopped: bool) {
    let (client, name) = database("command_revival_prepare").await;
    run_shared_revival_on(&client, &name, stopped, None).await;
}

async fn run_shared_revival_on(
    client: &Client,
    name: &str,
    stopped: bool,
    ambiguous_commit: Option<&mongodb::Database>,
) {
    let mut fixture = Box::pin(Fixture::with_budget(client, name, !stopped)).await;
    let revision = fixture.agent.revision;
    fixture.agent.status = AgentStatus::Paused;
    fixture.agent.revision += 1;
    fixture
        .store
        .save_agent(revision, fixture.agent.clone())
        .await
        .unwrap();
    if stopped {
        use layer2_core::admission::AdmissionControlStore;
        crate::store::admission_control::MongoAdmissionControlStore::open(client, name)
            .await
            .unwrap()
            .change(
                0,
                &SubjectId::new("operator"),
                "contain new work",
                true,
                100,
            )
            .await
            .unwrap();
        let service = SandboxService::new(
            fixture.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        );
        service.attach_platform_spend(fixture.store.clone());
        let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
        service.revive_for_command(proof).await.unwrap();
        let first = fixture
            .store
            .get_sandbox(&fixture.parent.id)
            .await
            .unwrap()
            .unwrap();
        let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
        service.revive_for_command(proof).await.unwrap();
        assert_eq!(
            fixture.store.get_sandbox(&fixture.parent.id).await.unwrap(),
            Some(first)
        );
    }
    let authority = Arc::new(ResourceAuthority {
        paused: !stopped,
        checks: AtomicUsize::new(0),
    });
    let execution = Arc::new(crate::commands::ResourceCommandExecution {
        source_guard: None,
        authority: authority.clone(),
        access: Arc::new(ResourceAccessService::new(
            fixture.store.clone(),
            Arc::new(Membership(MAX_MEMBERSHIP_AGE)),
        )),
        store: fixture.store.clone(),
        operations: fixture.execution.operations.clone(),
        context: fixture.execution.context.clone(),
    });
    assert_eq!(
        execution.check_queued(&fixture.command).await,
        if stopped {
            CommandReadiness::Ready
        } else {
            CommandReadiness::NeedsPreparation
        }
    );
    authority.checks.store(0, Ordering::SeqCst);
    let worker = AgentCommandWorker::new(
        fixture.store.clone(),
        execution.clone(),
        "revival-worker".into(),
    )
    .unwrap();
    worker
        .run_one(&fixture.command.receipt.envelope.command_id)
        .await
        .unwrap();
    if !stopped {
        assert_eq!(authority.checks.load(Ordering::SeqCst), 1);
    }
    let first = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.status, SandboxStatus::Reviving);
    let parent_lease = first.in_flight_operation().unwrap();
    assert_eq!(parent_lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(parent_lease.op_fence, 1);
    fixture
        .agent
        .hydrate_operation_lease(Some(parent_lease.clone()));
    let audits = fixture
        .store
        .command_authorization_audits(
            &fixture.command.receipt.envelope.command_id,
            &PageRequest::new(20, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(audits.items.len(), 1);
    assert_eq!(
        audits.items[0].resources[0].capability,
        ResourceCapability::Interact
    );
    assert_eq!(
        audits.items[0].resources[1].capability,
        ResourceCapability::ManageSandbox
    );
    worker
        .run_one(&fixture.command.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(
        fixture.store.get_sandbox(&fixture.parent.id).await.unwrap(),
        Some(first.clone())
    );
    let mut parked = fixture.command.clone();
    parked.revision += 1;
    assert_eq!(
        fixture
            .store
            .get_command(&fixture.command.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(parked.clone())
    );
    assert_eq!(
        fixture.store.get_agent(&fixture.agent.id).await.unwrap(),
        Some(fixture.agent.clone())
    );
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 0);
    let row = fixture
        .store
        .agent_commands
        .find_one(doc! {"_id":fixture.command.receipt.envelope.command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(row.get_str("last_command_revival").is_ok());
    assert_eq!(row.get_str("status").unwrap(), "admitted");
    let lease = row.get_document("revive_operation").unwrap();
    assert_eq!(lease.get_str("sandbox_id").unwrap(), first.id.as_str());
    let parent_lease = first.in_flight_operation().unwrap();
    assert_eq!(lease.get_str("op_id").unwrap(), parent_lease.op_id);
    assert_eq!(lease.get_i64("op_fence").unwrap(), 1);
    if !stopped {
        Box::pin(rollback::assert_trigger_rollback(
            &fixture,
            &first,
            &parked,
            ambiguous_commit.map(|admin| (admin, name)),
        ))
        .await;
    }
    client.database(name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn revival_transaction_refuses_claim_rejection_policy_and_unrelated_candidate_changes() {
    for change in ["claim", "reject", "policy", "candidate", "envelope"] {
        let (client, name) = database("command_revival_fences").await;
        let mut fixture = Fixture::new(&client, &name).await;
        if change == "envelope" {
            fixture.command.receipt.envelope.correlation_id = "another-correlation".into();
        }
        let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
        let mut mutation = fixture.mutation(proof);
        match change {
            "claim" => {
                fixture
                    .store
                    .claim_next_command(claim_request(
                        &fixture.agent,
                        "new-worker",
                        &layer2_core::now_rfc3339(),
                    ))
                    .await
                    .unwrap()
                    .unwrap();
            }
            "reject" => fixture
                .store
                .reject_unclaimed_command(
                    &fixture.command.receipt.envelope.command_id,
                    fixture.command.revision,
                    CommandFailureCode::AuthorityRevoked,
                    layer2_core::now_rfc3339(),
                )
                .await
                .unwrap(),
            "policy" => {
                fixture
                    .store
                    .resource_policies
                    .update_one(
                        doc! {"_id":fixture.parent.id.as_str()},
                        doc! {"$inc":{"revision":1_i64,"record.revision":1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "candidate" => {
                if let SandboxTransaction::SaveSandboxAndAppend { sandbox, .. } = &mut mutation {
                    sandbox.name = "unrelated-edit".into();
                }
            }
            _ => {}
        }
        let before = fixture.documents().await;
        assert!(fixture.store.commit(mutation).await.is_err(), "{change}");
        assert_eq!(fixture.documents().await, before, "{change}");
        client.database(&name).drop().await.unwrap();
    }
}

#[path = "command_revival_tests/commit_outcomes.rs"]
mod commit_outcomes;
#[path = "command_revival_tests/production_replay.rs"]
mod production_replay;

pub(in crate::store::sandbox_mongo_integration_tests) async fn revive_managed_sandbox(
    source: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
) -> (Sandbox, Sandbox) {
    crate::sandbox::worker::SandboxWorker::exercise_managed_command_revive(source).await
}

impl MongoSandboxStore {
    pub(crate) async fn prepare_shared_revive_command(
        &self,
        agent: &Agent,
        parent: &Sandbox,
    ) -> AdmittedAgentCommand {
        let database = self.client.database(&self.sandboxes.namespace().db);
        crate::store::migrations::prepare_bindings_for_test(&database).await;
        grant(self, parent).await;
        let claimed = admit_shared(self, agent, parent).await;
        self.release_command_claim(
            &claimed.work.lease.as_ref().unwrap().claim,
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
        self.get_command(&claimed.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap()
    }

    pub(crate) async fn schedule_shared_revive_command(
        &self,
        command: &AdmittedAgentCommand,
    ) -> SandboxLifecycleCommandResult {
        let access = ResourceAccessService::new(
            Arc::new(self.clone()),
            Arc::new(Membership(MAX_MEMBERSHIP_AGE)),
        );
        let proof = access
            .authorize_command_revival(&context(), "fixture-credential", command)
            .await
            .unwrap();
        self.schedule_command_revival(proof).await.unwrap()
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_message_revive() {
    use crate::dependency_test_support::owner_epoch_contract::{
        admitted_revive, assert_replacement_authorized, seed_owner_epoch,
    };

    let (client, name) = database("owner_epoch_message").await;
    let fixture = Fixture::new(&client, &name).await;
    seed_owner_epoch(&client, &name, &fixture.parent, 7).await;
    let mut agent = fixture.agent.clone();
    agent.status = AgentStatus::Paused;
    agent.revision += 1;
    fixture
        .store
        .save_agent(fixture.agent.revision, agent)
        .await
        .unwrap();
    let proof = fixture.proof(MAX_MEMBERSHIP_AGE).await;
    let service = SandboxService::new(
        fixture.store.clone(),
        Arc::new(InMemoryProfileStore::default()),
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    service.attach_platform_spend(fixture.store.clone());
    service.revive_for_command(proof).await.unwrap();
    let (previous, next) = admitted_revive(&fixture.store, &fixture.parent, 7).await;
    client.database(&name).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}
