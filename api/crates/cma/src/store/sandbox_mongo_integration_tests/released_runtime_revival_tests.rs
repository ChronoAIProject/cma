use super::command_ledger_tests::execution_tests::resource_execution::revival::revive_managed_sandbox;
use crate::store::released_runtimes::test_support::ControlledSource;
use crate::store::MongoSandboxStore;
use layer3_adapter::{ReleasedRuntime, ReleasedRuntimeSource};
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn command_revival_recheck_uses_the_captured_runtime() {
    let first = release(1, 'b');
    let current = release(2, 'c');
    let source = Arc::new(ControlledSource::new(first.clone()));
    source.advance_after_snapshot(current.clone());
    assert_eq!(source.snapshot(), first);
    assert_eq!(source.snapshot(), current);
    source.take_calls();

    let (revived, original) = revive_managed_sandbox(source.clone()).await;
    assert_eq!(revived.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        revived.retained_runtime_binding(),
        original.retained_runtime_binding()
    );
    assert!(revived.runtime_update_request().is_none());
    assert!(revived.pending_followup_update().is_none());
    assert!(source.take_calls().is_empty());
}

impl MongoSandboxStore {
    pub(crate) fn retained_pause_fixture_sandbox() -> layer2_core::sandbox::Sandbox {
        retained_sandbox("fixture-retained-pause")
    }

    pub(crate) async fn retained_revive_fixture_custody(
        client: &mongodb::Client,
        database: &str,
    ) -> crate::store::MongoSandboxCredentialStore {
        let key = crate::store::AuthEncryptionKey::from_base64(
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        crate::store::MongoSandboxCredentialStore::open(client, database, "test", &key)
            .await
            .unwrap()
    }

    pub(crate) async fn admit_provided_credential_pause_fixture(
        &self,
        custody: &crate::store::MongoSandboxCredentialStore,
        at: &str,
    ) -> (
        layer2_core::sandbox::Sandbox,
        crate::sandbox::CredentialMaterial,
    ) {
        use crate::auth::persistence::SecretValue;
        use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::sandbox_controls::atomic_pause_revive::{
            RetainedPause, RetainedPauseCause,
        };
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ApplyError;
        use layer2_core::sandbox::binding::ProvidedCredential;
        use layer2_core::sandbox::store::SandboxStore;
        use layer2_core::sandbox::SandboxCredentialSource;

        let mut active = retained_sandbox("sandbox-provided-retained-revive");
        let key =
            ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
        active.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        let authority = active.credential.current.as_mut().unwrap();
        authority.provider_key_id = format!("provided-{}", key.sha256());
        authority.provider_state_version = 1;
        authority.expires_at.clear();
        let material = CredentialMaterial {
            source: active.credential.source.clone(),
            github_route: None,
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            authority: authority.clone(),
            value: SecretValue::new(key.expose().into()),
        };
        self.create_sandbox(active.clone()).await.unwrap();
        custody.insert(material.clone()).await.unwrap();
        let mut session = self.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let session = match self
            .stage_retained_pause_with_agents(
                scope,
                &active,
                RetainedPause {
                    operation_id: "fixture-pause-provided-credential",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    at,
                    cause: RetainedPauseCause::Manual,
                    notice: None,
                },
            )
            .await
        {
            Ok((session, _, _)) => session,
            Err(ApplyError::Domain(error)) => panic!("retained provided credential Pause: {error}"),
            Err(ApplyError::Driver(error)) => panic!("retained provided credential Pause: {error}"),
        };
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        (active, material)
    }

    pub(crate) async fn admit_provided_credential_revive_fixture(
        &self,
        paused: &layer2_core::sandbox::Sandbox,
        at: &str,
    ) -> layer2_core::sandbox::Sandbox {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ApplyError;
        use layer2_core::sandbox::SandboxReviveCause;

        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let reviving = match self
            .admit_same_image_revive(
                &mut session,
                paused,
                SameImageRevive {
                    operation_id: "fixture-revive-provided-credential",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at,
                    pending_followup_update: None,
                },
            )
            .await
        {
            Ok((sandbox, _)) => sandbox,
            Err(ApplyError::Domain(error)) => {
                panic!("retained provided credential admission: {error}")
            }
            Err(ApplyError::Driver(error)) => {
                panic!("retained provided credential admission: {error}")
            }
        };
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        reviving
    }

    pub(crate) async fn admit_retained_pause_fixture(
        &self,
    ) -> (
        layer2_core::sandbox::Sandbox,
        crate::sandbox::worker::fenced_timeout::OperationContext,
        layer2_core::sandbox::Agent,
        Vec<layer2_core::sandbox::Agent>,
    ) {
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::sandbox_controls::atomic_pause_revive::{
            RetainedPause, RetainedPauseCause,
        };
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ApplyError;
        use layer2_core::sandbox::store::SandboxStore;
        use layer2_core::sandbox::{AgentStatus, AgentStopReason};
        use mongodb::bson::doc;

        let active = retained_sandbox("sandbox-retained-pause");
        self.create_sandbox(active.clone()).await.unwrap();
        let at = layer2_core::now_rfc3339();
        let mut live = ready_agent(&active, "agt_paused_sandbox_live");
        self.insert_retained_history_fixture(&mut live, &at).await;
        self.install_segmented_control_fixture(&live).await;
        let (mut starting, startup) = self
            .seed_retained_starting_agent_fixture(&active, &at)
            .await;
        starting.hydrate_operation_lease(Some(
            mongodb::bson::deserialize_from_document(startup.clone()).unwrap(),
        ));
        let mut stopped = ready_agent(&active, "agt_paused_sandbox_stopped");
        stopped
            .transition(
                AgentStatus::Stopped,
                at.clone(),
                Some(AgentStopReason::Owner),
            )
            .unwrap();
        let mut deleted = ready_agent(&active, "agt_paused_sandbox_deleted");
        deleted
            .transition(
                AgentStatus::Stopped,
                at.clone(),
                Some(AgentStopReason::Owner),
            )
            .unwrap();
        deleted
            .transition(AgentStatus::Deleted, at.clone(), None)
            .unwrap();
        let terminal_agents = vec![stopped, deleted];
        for agent in &terminal_agents {
            insert_agent(self, agent, &at).await;
        }
        let mut session = self.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let session = match self
            .stage_retained_pause_with_agents(
                scope,
                &active,
                RetainedPause {
                    operation_id: "fixture-pause",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    at: &at,
                    cause: RetainedPauseCause::Manual,
                    notice: None,
                },
            )
            .await
        {
            Ok((session, _, _)) => session,
            Err(ApplyError::Domain(error)) => panic!("Pause admission: {error}"),
            Err(ApplyError::Driver(error)) => panic!("Pause admission: {error}"),
        };
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        let waiting = self
            .agents
            .find_one(doc! {"_id": starting.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.get_document("op_lease").unwrap(), &startup);
        let operation = self
            .read_admitted_sandbox_operation(
                &active.id,
                layer2_core::sandbox_shard_id(active.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        let mut unchanged_agents = terminal_agents;
        unchanged_agents.push(starting);
        (active, operation, live, unchanged_agents)
    }

    pub(crate) async fn seed_retained_starting_agent_fixture(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        at: &str,
    ) -> (layer2_core::sandbox::Agent, mongodb::bson::Document) {
        use crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent;
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
        use layer2_core::sandbox::store::AgentStore;
        use layer2_core::sandbox::{AgentStatus, AgentWorkState};
        use mongodb::bson::{self, doc};

        let mut starting = ready_agent(sandbox, "agt_fixture_retained_starting");
        starting.status = AgentStatus::Starting;
        starting.conversation.conversation_id = None;
        starting.conversation.runtime_generation = None;
        starting.conversation.last_seq = 0;
        starting.ready_at = None;
        starting.work = AgentWorkState::settled(at.to_owned());
        self.create_agent(starting.clone()).await.unwrap();
        let startup = ActiveOpLease::successor(
            None,
            "fixture-starting-agent".into(),
            MajorOpKind::StartAgent,
            "fixture-member".into(),
            self.sandbox_phases("active")
                .server_time_ms()
                .await
                .unwrap(),
        )
        .unwrap();
        let startup = bson::serialize_to_document(&startup).unwrap();
        assert_eq!(
            self.agents
                .update_one(
                    doc! {"_id": starting.id.as_str()},
                    doc! {"$set": {"op_lease": &startup}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
        (starting, startup)
    }

    pub(crate) async fn verify_all_revive_causes_use_the_retained_image() {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use layer2_core::sandbox::lifecycle::MajorOpKind;
        use layer2_core::sandbox::store::SandboxStore;
        use layer2_core::sandbox::SandboxReviveCause;
        use layer3_adapter::ReleasedRuntimeSource;
        use mongodb::bson::doc;

        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database_name = format!("b3_revive_causes_{}", uuid::Uuid::new_v4().simple());
        let store = Self::open(&client, &database_name).await.unwrap();
        let source = ControlledSource::new(release(1, 'a'));
        let mut cases = Vec::new();
        for (key, cause) in [
            ("command", SandboxReviveCause::AgentMessage),
            ("workspace", SandboxReviveCause::WorkspaceCreation),
            ("agent", SandboxReviveCause::AgentCreation),
            ("control", SandboxReviveCause::ExplicitRequest),
            ("launch", SandboxReviveCause::TriggerLaunch),
            ("runtime-loss", SandboxReviveCause::RuntimeLost),
        ] {
            let sandbox = store
                .seed_retained_paused_sandbox(&format!("sandbox-revive-{key}"))
                .await;
            cases.push((key, cause, sandbox));
        }
        let latest = release(2, 'b');
        source.refresh_to(latest.clone());
        assert_eq!(source.snapshot(), latest);

        let mut session = client.start_session().await.unwrap();
        for (operation_id, cause, paused) in cases {
            let at = layer2_core::now_rfc3339();
            let retained = paused.retained_runtime_binding().unwrap();
            assert_ne!(retained.runtime_version, latest.agent);
            start_transaction(&mut session).await.unwrap();
            let staged = store
                .admit_same_image_revive(
                    &mut session,
                    &paused,
                    SameImageRevive {
                        operation_id,
                        owner_member: "fixture-member",
                        owner_epoch: 1,
                        cause,
                        at: &at,
                        pending_followup_update: None,
                    },
                )
                .await;
            let (admitted, lease) = match staged {
                Ok(result) => result,
                Err(crate::store::sandbox_transactions::ApplyError::Domain(error)) => {
                    panic!("{cause:?}: {error}")
                }
                Err(crate::store::sandbox_transactions::ApplyError::Driver(error)) => {
                    panic!("{cause:?}: {error}")
                }
            };
            assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
            assert_eq!(lease.op_fence, 1);
            assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 85_000);
            assert!(matches!(
                commit_transaction(&mut session).await,
                CommitOutcome::Committed
            ));
            let row = store
                .sandboxes
                .find_one(doc! {"_id": paused.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                row.get_str("runtime_image").unwrap(),
                retained.runtime_version
            );
            assert_eq!(admitted.lifecycle.home, paused.lifecycle.home);
            assert_eq!(admitted.retained_runtime_binding(), Some(retained));
            assert!(row.get("pending_followup_update").is_none());
            assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(admitted));
        }
        client.database(&database_name).drop().await.unwrap();
    }

    pub(crate) async fn verify_op7_admission_pins_retained_image_and_followup() {
        verify_op7_admission_pins_retained_image_and_followup().await;
    }

    pub(crate) async fn verify_op6_admission_keeps_the_running_generation_and_home() {
        verify_op6_admission_keeps_the_running_generation_and_home().await;
    }

    pub(crate) async fn admit_retained_reopen_slots(
        &self,
        at: &str,
        followup_image: &str,
        credential_expires_at: Option<&str>,
    ) -> (
        layer2_core::sandbox::Sandbox,
        [layer2_core::sandbox::Agent; 3],
    ) {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ApplyError;
        use layer2_core::sandbox::{AgentStatus, SandboxReviveCause};

        let mut paused = paused_retained_sandbox("sbx_reopen_slots");
        if let Some(expires_at) = credential_expires_at {
            paused.credential.current.as_mut().unwrap().expires_at = expires_at.to_owned();
        }
        self.insert_retained_paused_fixture(&paused).await;
        let mut agents = ["agt_reopen_first", "agt_reopen_invalid", "agt_reopen_last"]
            .map(|id| ready_agent(&paused, id));
        for agent in &mut agents {
            agent.status = AgentStatus::Paused;
            self.insert_retained_history_fixture(agent, at).await;
        }
        self.install_segmented_control_fixture(&agents[0]).await;
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let reviving = match self
            .admit_same_image_revive(
                &mut session,
                &paused,
                SameImageRevive {
                    operation_id: "fixture-reopen-slots",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at,
                    pending_followup_update: Some(followup_image),
                },
            )
            .await
        {
            Ok((sandbox, _)) => sandbox,
            Err(ApplyError::Domain(error)) => panic!("admit retained reopen slots: {error}"),
            Err(ApplyError::Driver(error)) => panic!("admit retained reopen slots: {error}"),
        };
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        (reviving, agents)
    }

    pub(crate) async fn insert_retained_history_fixture(
        &self,
        agent: &mut layer2_core::sandbox::Agent,
        at: &str,
    ) {
        use crate::store::{agent_log::log_document, agents::agent_document};
        use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};

        agent.conversation.last_seq = 2;
        self.agents
            .insert_one(agent_document(agent).unwrap())
            .await
            .unwrap();
        let kinds = [
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
            },
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        ];
        let logs = kinds.into_iter().enumerate().map(|(index, kind)| {
            log_document(&AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: index as u64 + 1,
                appended_at: at.to_owned(),
                kind,
            })
            .unwrap()
        });
        self.agent_log.insert_many(logs).await.unwrap();
    }

    pub(crate) async fn reserve_retained_reopen_fixture_command(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        agent: &layer2_core::sandbox::Agent,
    ) -> layer2_core::sandbox::agent_io::AdmittedAgentCommand {
        use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
            record, work_tests::live_request,
        };
        use layer2_core::sandbox::agent_io::AgentCommandStore;

        record(
            self.reserve_command(live_request(agent, sandbox, "fixture-reopen-input"))
                .await
                .unwrap(),
        )
    }

    pub(crate) async fn seed_retained_paused_sandbox(
        &self,
        id: &str,
    ) -> layer2_core::sandbox::Sandbox {
        let sandbox = paused_retained_sandbox(id);
        self.insert_retained_paused_fixture(&sandbox).await;
        sandbox
    }

    async fn insert_retained_paused_fixture(&self, sandbox: &layer2_core::sandbox::Sandbox) {
        use layer2_core::sandbox::store::SandboxStore;
        self.create_sandbox(sandbox.clone()).await.unwrap();
        // Direct dispatch fixtures start with an incumbent retained receiver.
        crate::dependency_test_support::owner_epoch_contract::seed_owner_epoch(
            &self.client,
            &self.sandboxes.namespace().db,
            sandbox,
            1,
        )
        .await;
    }
}

pub(super) fn paused_retained_sandbox(id: &str) -> layer2_core::sandbox::Sandbox {
    use layer2_core::sandbox::{SandboxHomeRecovery, SandboxStatus};

    let mut sandbox = retained_sandbox(id);
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.status = SandboxStatus::Paused;
    let attachment = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: attachment.identity().unwrap(),
        source_generation: 1,
        resume_pause: None,
    }));
    sandbox
}

async fn verify_op6_admission_keeps_the_running_generation_and_home() {
    use crate::store::agent_log_segments::transaction_scope::TransactionScope;
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_maintenance::mongo_integration_tests::{insert_agent, ready_agent};
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
    use layer2_core::sandbox::{AgentStatus, SandboxStatus};
    use mongodb::bson::doc;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database_name = format!("b3_pause_admission_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &database_name)
        .await
        .unwrap();
    let mut active = retained_sandbox("sandbox-retained-pause");
    active.profile.always_on = Some(true);
    store.create_sandbox(active.clone()).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let request = |cause| RetainedPause {
        operation_id: "fixture-op-6",
        owner_member: "fixture-member",
        owner_epoch: 1,
        at: &at,
        cause,
        notice: None,
    };
    let mut session = client.start_session().await.unwrap();

    let busy = retained_sandbox("sandbox-busy-during-pause");
    store.create_sandbox(busy.clone()).await.unwrap();
    let mut working = ready_agent(&busy, "agt_busy_during_pause");
    working.status = AgentStatus::Working;
    insert_agent(&store, &working, &at).await;
    for cause in [
        RetainedPauseCause::Inactivity { eligible_at: &at },
        RetainedPauseCause::SpendStop,
    ] {
        let scope = TransactionScope::start(&mut session).await.unwrap();
        assert!(matches!(
            store
                .stage_retained_pause_with_agents(scope, &busy, request(cause))
                .await,
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        ));
        session.abort_transaction().await.unwrap();
    }
    assert_eq!(store.get_sandbox(&busy.id).await.unwrap(), Some(busy));

    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .stage_retained_pause(
                &mut session,
                &active,
                request(RetainedPauseCause::Inactivity { eligible_at: &at }),
            )
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();

    start_transaction(&mut session).await.unwrap();
    let (pausing, lease) = match store
        .stage_retained_pause(&mut session, &active, request(RetainedPauseCause::Manual))
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 25_000);
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    session.abort_transaction().await.unwrap();

    start_transaction(&mut session).await.unwrap();
    let (pausing, lease) = match store
        .stage_retained_pause(
            &mut session,
            &active,
            request(RetainedPauseCause::SpendStop),
        )
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(lease.op_fence, 1);
    assert_eq!(pausing.lifecycle.home, active.lifecycle.home);
    assert_eq!(pausing.runtime, active.runtime);
    assert_eq!(pausing.profile.always_on, Some(true));
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(pausing));
    let row = store
        .sandboxes
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("runtime_generation").unwrap(), 1);
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "spend_stop");
    client.database(&database_name).drop().await.unwrap();
}

async fn verify_op7_admission_pins_retained_image_and_followup() {
    use crate::store::sandbox_controls::atomic_pause_revive::{
        ReviveBatchDispatch, SameImageRevive,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use cma_core_store::guarded::TransitionOutcome;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
    use layer2_core::sandbox::{SandboxReviveCause, SandboxStatus};
    use mongodb::bson::doc;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database_name = format!("b3_revive_admission_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &database_name)
        .await
        .unwrap();
    let mut paused = paused_retained_sandbox("sandbox-paused-update");
    let authority = paused.credential.current.as_mut().unwrap();
    let expired = std::time::SystemTime::now() - std::time::Duration::from_secs(3_600);
    authority.issued_at = layer2_core::rfc3339_at(expired - std::time::Duration::from_secs(3_600));
    authority.expires_at = layer2_core::rfc3339_at(expired);
    store.insert_retained_paused_fixture(&paused).await;
    let retained_image = &paused.retained_runtime_binding().unwrap().runtime_version;
    let target = release(1, 'b').agent;
    let at = layer2_core::now_rfc3339();
    let request = || SameImageRevive {
        operation_id: "fixture-op-7",
        owner_member: "fixture-member",
        owner_epoch: 1,
        cause: SandboxReviveCause::ExplicitRequest,
        at: &at,
        pending_followup_update: Some(&target),
    };

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let (reviving, lease) = match store
        .admit_same_image_revive(&mut session, &paused, request())
        .await
    {
        Ok(value) => value,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(paused.clone())
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 85_000);

    let row = store
        .sandboxes
        .find_one(doc! { "_id": paused.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("runtime_image").unwrap(), retained_image);
    assert_eq!(row.get_str("pending_followup_update").unwrap(), target);
    let renewed = row.get_document("op_revive_credential_renewal").unwrap();
    assert_eq!(
        renewed.get_i64("generation").unwrap() as u64,
        paused.credential.next_generation().unwrap(),
    );
    assert_eq!(renewed.get_str("scope_sha256").unwrap().len(), 64);
    assert_eq!(reviving.credential, paused.credential);
    assert_eq!(
        row.get_i64("runtime_generation").unwrap() as u64,
        paused.lifecycle.runtime_generation_high_water + 1,
    );
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    assert_eq!(reviving.profile, paused.profile);
    assert!(reviving.runtime_update_request().is_none());
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(reviving.clone())
    );

    let dispatch = ReviveBatchDispatch {
        runtime_id: paused
            .retained_runtime_binding()
            .unwrap()
            .runtime_id
            .clone(),
        boot_id: "b".repeat(32),
        home_identity: reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        payload_sha256: "c".repeat(64),
        tombstones: Vec::new(),
    };
    let operation = store
        .read_admitted_sandbox_operation(
            &paused.id,
            layer2_core::sandbox_shard_id(paused.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    for _ in 0..2 {
        start_transaction(&mut session).await.unwrap();
        assert!(matches!(
            store
                .core()
                .stage_revive_batch(&store, &mut session, &reviving, &operation, &dispatch)
                .await,
            Ok(TransitionOutcome::Applied),
        ));
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
    }
    let changed = ReviveBatchDispatch {
        payload_sha256: "d".repeat(64),
        ..dispatch.clone()
    };
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .core()
            .stage_revive_batch(&store, &mut session, &reviving, &operation, &changed)
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    ));
    session.abort_transaction().await.unwrap();
    let mut stale = operation.clone();
    stale.lease.op_fence += 1;
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .core()
            .stage_revive_batch(&store, &mut session, &reviving, &stale, &changed)
            .await,
        Ok(TransitionOutcome::StaleFence),
    ));
    session.abort_transaction().await.unwrap();
    let mut superseded = operation.clone();
    superseded.attempt += 1;
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .core()
            .stage_revive_batch(&store, &mut session, &reviving, &superseded, &changed)
            .await,
        Ok(TransitionOutcome::Superseded),
    ));
    session.abort_transaction().await.unwrap();
    let saved = store
        .sandboxes
        .find_one(doc! { "_id": paused.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        mongodb::bson::deserialize_from_document::<ReviveBatchDispatch>(
            saved.get_document("op_revive_dispatch").unwrap().clone()
        )
        .unwrap(),
        dispatch,
    );

    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .admit_same_image_revive(&mut session, &paused, request())
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(reviving));
    client.database(&database_name).drop().await.unwrap();
}

fn release(revision: u64, digest: char) -> ReleasedRuntime {
    ReleasedRuntime {
        lane_revisions: None,
        revision,
        agent: format!(
            "registry.example/runtime@sha256:{}",
            digest.to_string().repeat(64)
        ),
        machine: None,
    }
}

pub(super) fn retained_sandbox(id: &str) -> layer2_core::sandbox::Sandbox {
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxWorkState};
    use layer3_adapter::agent_sandbox::{
        NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolHomeOrigin,
        NativePoolPodPolicy, NativePoolSpec,
    };
    use layer3_adapter::runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL};
    use layer3_adapter::runtime_versions::{
        RUNTIME_BOOTSTRAP_VERSION_LABEL, RUNTIME_HOME_LAYOUT_VERSION,
    };
    use layer3_adapter::{
        HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
        RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
    };

    let mut sandbox = active_sandbox(id);
    sandbox.credential.current.as_mut().unwrap().expires_at = "2099-01-01T00:00:00Z".into();
    let image = release(1, 'a').agent;
    let binding = sandbox.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:controller-fixture".into();
    binding.runtime_version.clone_from(&image);
    binding.boot_id = Some("a".repeat(32));
    sandbox.work = SandboxWorkState::settled(sandbox.updated_at.clone());
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "fixture-storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(&sandbox.id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority("native-vct-empty-v1", &["b3", "fixture", "runtime"])
            .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: RuntimeImage {
                    uri: image,
                    labels: [
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.to_string(),
                        ),
                        (
                            RUNTIME_BOOTSTRAP_LABEL.into(),
                            RUNTIME_BOOTSTRAP_VERSION_LABEL.into(),
                        ),
                        (
                            RUNTIME_HOME_LAYOUT_LABEL.into(),
                            RUNTIME_HOME_LAYOUT_VERSION.into(),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "fixture-runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "fixture-pool".into(),
            uid: "fixture-pool-uid".into(),
            template_name: "fixture-template".into(),
            template_uid: "fixture-template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "fixture-claim".into(),
        uid: "fixture-claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: "controller-fixture".into(),
            pvc_uid: "volume-fixture".into(),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "volume-fixture".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    sandbox
}

impl crate::store::MongoSandboxStore {
    pub(crate) fn native_retained_home_and_runtime_fixture(
        id: &str,
    ) -> (
        Box<layer2_core::sandbox::SandboxHome>,
        layer2_core::sandbox::RuntimeBinding,
    ) {
        let sandbox = retained_sandbox(id);
        (
            sandbox.lifecycle.home.expect("retained fixture home"),
            sandbox.runtime.expect("retained fixture runtime"),
        )
    }
}
