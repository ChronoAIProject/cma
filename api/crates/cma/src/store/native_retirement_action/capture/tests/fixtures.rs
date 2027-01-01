use super::super::MongoSandboxStore;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::outbox_debts::UnbindTarget;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementMember;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::SubjectId;
use mongodb::bson::{self, doc};

impl MongoSandboxStore {
    pub(crate) async fn check_retirement_removal(
        &self,
        target: &crate::sandbox::native_retire::RetireTarget<'_>,
        now: Option<&str>,
    ) -> Result<bool, SandboxStoreError> {
        use crate::sandbox::native_retire::RetireTarget;

        // Own the identity, as `publish_retirement` does, so the future is
        // Send for every session borrow and can run on a measured worker.
        let fence = target.write_fence;
        let checked = (
            self.clone(),
            target.sandbox_id.clone(),
            target.owner.clone(),
            target.op_id.to_owned(),
            now.map(str::to_owned),
        );
        self.core()
            .retirement_transaction(
                &checked,
                |tx, (store, sandbox_id, owner, op_id, now)| {
                    Box::pin(async move {
                        let target = RetireTarget {
                            sandbox_id,
                            owner,
                            op_id,
                            write_fence: fence,
                        };
                        crate::store::sandbox_transactions::atomic_retire::retirement_allows_removal(
                            store,
                            tx,
                            &target,
                            now.as_deref(),
                        )
                        .await
                    })
                },
                async |_| Ok(None),
            )
            .await
    }

    pub(crate) async fn assert_b5_startup_interrupted(
        &self,
        agent: &layer2_core::AgentId,
        command: &layer2_core::ids::AgentCommandId,
        before: Option<&layer2_core::sandbox::FirstMessageRecord>,
    ) {
        use layer2_core::sandbox::store::AgentStore as _;
        use layer2_core::sandbox::FirstMessageDelivery;

        let terminal = self.get_agent(agent).await.unwrap().unwrap();
        let row = self
            .agent_commands
            .find_one(doc! { "_id": command.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "interrupted");
        assert_eq!(
            row.get_document("interruption")
                .unwrap()
                .get_i64("event_cursor")
                .unwrap(),
            i64::try_from(terminal.conversation.last_seq).unwrap(),
        );
        if let Some(before) = before {
            let first = terminal.conversation.first_message.unwrap();
            assert_eq!(first.state, FirstMessageDelivery::Failed);
            assert!(!first.failure.as_ref().unwrap().retryable);
            let mut prior_evidence = first;
            prior_evidence.state = before.state;
            prior_evidence.failed_at.clone_from(&before.failed_at);
            prior_evidence.failure.clone_from(&before.failure);
            assert_eq!(&prior_evidence, before);
        }
    }

    pub(crate) async fn seed_b5_startup_command(
        &self,
        parent: &Sandbox,
        agent: &layer2_core::sandbox::Agent,
    ) -> layer2_core::sandbox::agent_io::AdmittedAgentCommand {
        self.seed_b5_command(parent, agent, true).await
    }

    pub(crate) async fn seed_b5_command(
        &self,
        parent: &Sandbox,
        agent: &layer2_core::sandbox::Agent,
        startup: bool,
    ) -> layer2_core::sandbox::agent_io::AdmittedAgentCommand {
        use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
            record, request,
        };
        use layer2_core::sandbox::agent_io::AgentCommandStore as _;

        let mut reservation = request(agent, parent, "retirement-startup");
        let now = std::time::SystemTime::now();
        reservation.admitted_at = layer2_core::rfc3339_at(now);
        reservation.queue_deadline =
            layer2_core::rfc3339_at(now + std::time::Duration::from_secs(60));
        let command = record(self.reserve_command(reservation).await.unwrap());
        if !startup {
            return command;
        }
        let changed = self.agent_commands
            .update_one(
                doc! { "_id": command.receipt.envelope.command_id.as_str() },
                doc! { "$set": { "status": "pending_startup", "record.status": "pending_startup" } },
            )
            .await.unwrap();
        assert_eq!(changed.matched_count, 1);
        command
    }

    pub(crate) async fn seed_b5_claimed_start(&self, agent: &layer2_core::sandbox::Agent) -> u64 {
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let lease = ActiveOpLease::successor(
            None,
            "test-old-start".into(),
            MajorOpKind::StartAgent,
            "previous-worker".into(),
            now,
        )
        .unwrap();
        let mut fields = crate::store::agents::agent_replacement_fields(agent).unwrap();
        fields.insert("op_lease", bson::serialize_to_document(&lease).unwrap());
        let changed = self
            .agents
            .update_one(doc! { "_id": agent.id.as_str() }, doc! { "$set": fields })
            .await
            .unwrap();
        assert_eq!(changed.matched_count, 1);
        lease.op_fence
    }

    pub(crate) async fn assert_b5_old_start_refused(
        &self,
        agent: &layer2_core::AgentId,
        fence: u64,
    ) {
        use cma_core_store::guarded::TransitionOutcome;
        let mut tx = self.client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut tx)
            .await
            .unwrap();
        let result = cma_core_store::guarded_update!(
            &self.agents,
            &mut tx,
            agent.as_str(),
            fence,
            "starting",
            doc! { "$set": { "status": "ready" } },
        )
        .await
        .unwrap();
        tx.abort_transaction().await.unwrap();
        assert_eq!(result, TransitionOutcome::StaleFence);
    }
}

impl MongoSandboxStore {
    pub(crate) async fn open_routed_retirement_fixture() -> (mongodb::Database, Self) {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!("cma_b5_routes_{}", uuid::Uuid::new_v4().simple()));
        crate::store::migrations::prepare_bindings_for_test(&database).await;
        let store = Self::open(&client, database.name()).await.unwrap();
        (database, store)
    }

    pub(crate) async fn seed_b5_retirement_issuance(
        &self,
        parent: &Sandbox,
        mint: &str,
        provider_identity: &str,
    ) {
        let database = self.client.database(&self.sandboxes.namespace().db);
        let mut session = self.client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        crate::store::work_schema::floor::retain(self, &mut session)
            .await
            .unwrap();
        database
            .collection::<bson::Document>(crate::store::sandbox_credentials::issuance::COLLECTION)
            .insert_one(doc! {
                "_id": parent.id.as_str(), "document_schema_version": 1_i64,
                "record": {
                    "operation_id": mint, "sandbox_id": parent.id.as_str(),
                    "owner": parent.owner.as_str(), "generation": 1_i64,
                    "identity": { "kind": "prepared",
                        "provider_identity": provider_identity,
                        "request_digest": "b".repeat(64) },
                    "original_holder": "fixture-create-manager", "original_fence": 1_i64,
                    "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                    "state": "accepted",
                },
            })
            .session(&mut session)
            .await
            .unwrap();
        let matched = self
            .sandboxes
            .update_one(
                doc! { "_id": parent.id.as_str() },
                doc! { "$set": { "credential_issuance_fence": 1_i64 } },
            )
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(matched.matched_count, 1);
        session.commit_transaction().await.unwrap();
    }

    pub(crate) async fn seed_b5_owned_route(
        &self,
        database: &mongodb::Database,
        parent: &Sandbox,
        label: &str,
        creation_key: &str,
    ) -> (String, UnbindTarget) {
        use crate::store::bots::MongoBotStore;
        use layer2_core::bots::{BotChannel, BotState, BotStore};
        use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
        use layer2_core::sandbox::binding::{
            map_profile, BindingState, BindingStore, BindingWork, ProviderBinding,
        };

        let profile = serde_json::json!({
            "schema_version": 1,
            "metadata": {"name": "fixture-route", "owner": {"kind": "human", "subject": parent.owner.as_str()}, "provider": "registered"},
            "model": {"access": "managed", "service": AgentProvider::default().connection_services().managed,
                      "api_type": "supported", "model": "test", "thinking_effort": "medium"},
            "permission": {"action_mode": "guarded"}, "context": {},
            "environment": {"size": {"cpu_cores": 1, "memory_gib": 2}, "workspace": {"type": "directory", "name": "project"}}
        });
        let digest = format!("sha256:{}", content_digest(&profile).unwrap());
        let plan = map_profile(
            profile,
            &digest,
            AgentProvider::default(),
            "supported",
            ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8_000,
                min_memory_mib: 512,
                max_memory_mib: 16_384,
            },
        )
        .unwrap();
        let binding_id = format!("fixture-binding-{label}");
        let mut binding = ProviderBinding::new(
            binding_id.clone(),
            SubjectId::new("fixture-manager"),
            plan,
            creation_key.repeat(64),
            parent.created_at.clone(),
        )
        .unwrap();
        binding.sandbox_id = parent.id.clone();
        self.save_binding(None, binding.clone()).await.unwrap();
        binding.state = BindingState::Ready;
        binding.work = BindingWork::Idle;
        binding.advance_revision(parent.created_at.clone()).unwrap();
        self.save_binding(Some(1), binding).await.unwrap();

        let target = UnbindTarget {
            channel_id: format!("fixture-channel-{label}"),
            connection_ref: "fixture-shared-connection".into(),
            binding_id,
            version: 8,
        };
        let mut bot =
            crate::store::bots_mongo_integration_tests::bot(parent.owner.as_str(), creation_key);
        bot.request.external_bot_id.clear();
        bot.request.connection_ref = Some(target.connection_ref.clone());
        bot.state = BotState::Active;
        bot.work = None;
        bot.resources.channel = Some(BotChannel {
            channel_id: target.channel_id.clone(),
            record_id: bot.record_id.clone(),
            version: target.version,
            binding_id: target.binding_id.clone(),
            level: "l1".into(),
            callback_url: "https://fixture.invalid/callback".into(),
            event_url: "https://fixture.invalid/events".into(),
        });
        let bots = MongoBotStore::open(database.client(), database.name())
            .await
            .unwrap();
        bots.insert(&bot).await.unwrap();
        (bot.bot_id, target)
    }

    pub(crate) async fn seed_native_retirement_fixture(
        &self,
        sandbox_id: &str,
    ) -> ReviewedRetirementMember {
        use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
        use crate::store::sandbox_operator_mongo_integration_tests::sandbox;
        use layer2_core::sandbox::store::SandboxStore;

        let mut sandbox = sandbox(
            sandbox_id,
            "fixture-owner",
            sandbox_id,
            SandboxStatus::Active,
            "fixture-original-image",
        );
        let home = native_home(&sandbox.id);
        let runtime = sandbox.runtime.as_mut().unwrap();
        runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        runtime.runtime_version = home
            .native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
            .clone();
        sandbox.work.settle(sandbox.updated_at.clone());
        let member = ReviewedRetirementMember {
            batch_sha256: "a".repeat(64),
            member_sha256: "b".repeat(64),
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            created_at: sandbox.created_at.clone(),
            revision: sandbox.revision,
            status: sandbox.status,
            last_activity_at: sandbox.last_activity_at.clone(),
            idle_before: "2026-09-17T00:00:00Z".into(),
            runtime: runtime.clone(),
            home: Box::new(home),
        };
        sandbox.lifecycle.home = Some(member.home.clone());
        self.create_sandbox(sandbox).await.unwrap();
        member
    }

    pub(crate) async fn seal_retirement(
        &self,
        request: &RetireRequest<'_>,
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        self.seal_retirement_with_wake(request, |_, _| {}).await
    }
}
