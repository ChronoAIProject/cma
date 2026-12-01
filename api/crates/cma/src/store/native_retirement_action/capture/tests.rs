use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::outbox_debts::DebtResource;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementMember;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxStatus;
use layer2_core::{SandboxId, SubjectId};

fn origin() -> Origin {
    let sandbox_id = SandboxId("retirement-fixture".into());
    Origin {
        resource: DebtResource::Sandbox(sandbox_id.clone()),
        sandbox_id,
        owner_id: SubjectId("owner-fixture".into()),
        op_id: "retire-fixture".into(),
        op_fence: 5,
        write_fence: 7,
    }
}

fn plan(origin: &Origin) -> DebtPlan<'_> {
    DebtPlan {
        origin,
        intents: Vec::new(),
        no_effect: Vec::new(),
    }
}

fn empty_inventory(plan: &mut DebtPlan<'_>) -> ExpectedDebtGroups {
    ExpectedDebtGroups {
        credential: plan.group(CompensationDebtKind::CredentialRevoke, None, Vec::new()),
        channel: plan.group(CompensationDebtKind::ChannelUnbind, None, Vec::new()),
        home: plan.group(CompensationDebtKind::HomeStorageRelease, None, Vec::new()),
    }
}

#[test]
fn retirement_empty_inventory_preserves_original_custody_across_takeover() {
    let accepted = origin();
    let mut owner = plan(&accepted);
    let debts = empty_inventory(&mut owner);
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    let successor = Origin {
        write_fence: accepted.write_fence + 1,
        ..accepted.clone()
    };
    let mut resumed = plan(&successor);
    assert_eq!(empty_inventory(&mut resumed), debts);
    assert_eq!(owner.no_effect, resumed.no_effect);
    assert_eq!(owner.no_effect.len(), 3);
    assert!(owner.intents.is_empty());
    assert!(owner.no_effect.iter().all(|proof| {
        proof.owner_id == accepted.owner_id
            && proof.sandbox_id == accepted.sandbox_id
            && proof.op_id == accepted.op_id
            && proof.origin_fence == accepted.op_fence
    }));
}

#[test]
fn retirement_inventory_rejects_superseded_operation_and_wrong_groups() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let expected = empty_inventory(&mut original);
    for changed in [
        Origin {
            op_id: "successor".into(),
            ..accepted.clone()
        },
        Origin {
            op_fence: accepted.op_fence + 1,
            ..accepted.clone()
        },
        {
            let sandbox_id = SandboxId("foreign".into());
            Origin {
                resource: DebtResource::Sandbox(sandbox_id.clone()),
                sandbox_id,
                ..accepted.clone()
            }
        },
    ] {
        assert!(validate_expected_debts(&changed, &expected).is_err());
    }

    let mut swapped = expected.clone();
    std::mem::swap(&mut swapped.credential, &mut swapped.home);
    assert!(validate_expected_debts(&accepted, &swapped).is_err());
}

#[test]
fn retirement_inventory_neither_duplicates_old_debt_nor_creates_a_no_effect_proof() {
    let accepted = origin();
    let debt_kind = CompensationDebtKind::HomeStorageRelease;
    let inherited = DebtRef {
        key: "b".repeat(64),
        kind: debt_kind,
        origin_fence: 3,
    };
    let mut original = plan(&accepted);
    let mut debts = empty_inventory(&mut original);
    let mut inherited_plan = plan(&accepted);
    debts.home = inherited_plan.group(debt_kind, None, vec![inherited.clone(), inherited.clone()]);
    assert_eq!(
        debts.home,
        ExpectedDebtGroup::Debts {
            debts: vec![inherited.clone()]
        }
    );
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    assert!(inherited_plan.no_effect.is_empty());
    assert!(inherited_plan.intents.is_empty());

    debts.home = ExpectedDebtGroup::Debts {
        debts: vec![inherited.clone(), inherited],
    };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
    debts.home = ExpectedDebtGroup::Debts { debts: Vec::new() };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
}

#[test]
fn independent_debt_references_can_cross_the_parent_fence() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let mut debts = empty_inventory(&mut original);
    let kind = CompensationDebtKind::ChannelUnbind;
    let mut independent = plan(&accepted);
    debts.channel = independent.group(
        kind,
        None,
        ['a', 'b', 'c']
            .into_iter()
            .zip([4, 5, 6])
            .map(|(key, origin_fence)| DebtRef {
                key: key.to_string().repeat(64),
                kind,
                origin_fence,
            })
            .collect(),
    );
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    assert!(independent.no_effect.is_empty());
    debts.channel = ExpectedDebtGroup::Debts {
        debts: vec![DebtRef {
            key: accepted.debt_key(kind),
            kind,
            origin_fence: accepted.op_fence + 1,
        }],
    };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
}

#[test]
fn only_the_outbox_identity_duplicate_can_replay_a_retirement_body() {
    use super::super::OutboxIdentityCollision;
    use crate::store::outbox_debts::WriterError;
    use mongodb::error::{
        BulkWriteError, CommandError, ErrorKind, InsertManyError, WriteError, WriteFailure,
    };
    for (collection, index, retry) in [
        ("outbox_debts", "_id_", true),
        ("outbox_debts", "debt_key_1", true),
        ("outbox_debts", "unrelated_unique", false),
        ("sandbox_events", "_id_", false),
    ] {
        let wire = doc! {
            "index": 0_i64,
            "code": 11000,
            "errmsg": format!("E11000 duplicate key error collection: fixture.{collection} index: {index} dup key: {{ _id: fixture }}"),
        };
        let write: WriteError = bson::deserialize_from_document(wire.clone()).unwrap();
        let command: CommandError = bson::deserialize_from_document(wire.clone()).unwrap();
        let insert_many: InsertManyError = bson::deserialize_from_document(doc! {
            "writeErrors": [wire],
        })
        .unwrap();
        let mut bulk = BulkWriteError::default();
        bulk.write_errors.insert(0, write.clone());
        for kind in [
            ErrorKind::Write(WriteFailure::WriteError(write)),
            ErrorKind::Command(command),
            ErrorKind::InsertMany(insert_many),
            ErrorKind::BulkWrite(bulk),
        ] {
            let error: mongodb::error::Error = kind.into();
            let original = error.to_string();
            let RetirementApplyError::Driver(error) = debt_writer_error(WriterError::Mongo(error))
            else {
                panic!("expected the duplicate driver error");
            };
            assert_eq!(super::super::retryable_body_error(&error), retry);
            let source = error.get_custom::<OutboxIdentityCollision>();
            assert_eq!(source.is_some(), retry);
            assert_eq!(
                source.map_or(&error, |collision| &collision.0).to_string(),
                original
            );
        }
    }
}

#[test]
fn historical_key_coverage_preserves_issuer_ambiguity() {
    use crate::store::native_retirement_action::transaction::HistoricalObligations;
    let mut historical = HistoricalObligations::default();
    let kind = CompensationDebtKind::CredentialRevoke;
    historical
        .record(
            &doc! { "payload": { "legacy_provider_key_ids": ["historical-key"] } },
            kind,
            true,
        )
        .unwrap();
    let key = |issuer: &str| CredentialTarget::Key {
        provider_identity: issuer.into(),
        provider_key_id: "historical-key".into(),
    };
    assert!(historical.covers_credential_key("historical-key", Some(1), 1));
    assert!(!historical.covers_credential_key("historical-key", Some(2), 2));
    historical.credential.push(key("first-issuer"));
    assert!(historical.covers_credential_key("historical-key", None, 0));
    assert!(!historical.covers_credential_key("historical-key", Some(2), 1));
    historical.credential.push(key("second-issuer"));
    assert!(!historical.covers_credential_key("historical-key", None, 0));
    assert!(!historical.covers_credential_key("unrelated-key", None, 0));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn seal_preserves_migrated_debt_when_the_native_counter_starts_at_its_fence() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use layer2_core::sandbox::store::SandboxStore as _;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "b5_legacy_collision_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let parent = crate::store::sandbox_mongo_integration_tests::sandbox("sbx_migrated_collision");
    store.create_sandbox(parent.clone()).await.unwrap();
    let parents = database.collection::<Document>("sandboxes");
    let filter = doc! { "_id": parent.id.as_str() };
    parents
        .update_one(filter.clone(), doc! { "$unset": { "op_lease": "" } })
        .await
        .unwrap();
    let kind = CompensationDebtKind::CredentialRevoke;
    let key = cma_service_migrations::lifecycle_v2::debt_key(parent.id.as_str(), kind.as_str(), 1);
    let migrated = doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": parent.id.as_str(),
        "owner_id": parent.owner.as_str(), "kind": kind.as_str(), "op_fence": 1_i64,
        "payload": { "legacy_provider_key_ids": ["migrated-key"] },
        "status": "pending", "attempts": 0_i32,
        "next_attempt_at_ms": 1_000_i64, "created_at_ms": 1_000_i64,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
    };
    let debts = database.collection::<Document>("outbox_debts");
    debts.insert_one(migrated.clone()).await.unwrap();
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": parent.id.as_str(), "record": {
                "operation_id": "newly-observed-mint", "sandbox_id": parent.id.as_str(),
                "owner": parent.owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": "a".repeat(64),
                              "request_digest": "b".repeat(64) },
                "original_holder": "fixture-manager", "original_fence": 1_i64,
                "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                "state": "accepted",
            },
        })
        .await
        .unwrap();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "retire-collision-fixture",
        member: "fixture-manager",
        now_ms: 1_800_000_000_000,
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected both original and fresh credential debt at admission");
    };
    assert_eq!(receipt.op_fence, 2);
    assert_eq!(
        debts.find_one(doc! { "_id": &key }).await.unwrap(),
        Some(migrated)
    );
    let new_key = layer2_core::DeterministicKeyTree::new(parent.id.as_str(), request.op_id, 2)
        .compensation_debt_key(kind);
    let row = debts
        .find_one(doc! { "_id": &new_key, "op_id": request.op_id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "pending");
    let parent_row = parents.find_one(filter).await.unwrap().unwrap();
    assert!(!parent_row.contains_key("retirement_preemption"));
    let groups: ExpectedDebtGroups = bson::deserialize_from_document(
        parent_row
            .get_document("retirement_expected_debt_groups")
            .unwrap()
            .clone(),
    )
    .unwrap();
    let ExpectedDebtGroup::Debts { debts: expected } = groups.credential else {
        panic!("expected both payable credential references");
    };
    let exact = [(key, 1), (new_key, 2)].map(|(key, origin_fence)| DebtRef {
        key,
        kind,
        origin_fence,
    });
    assert_eq!(expected.len(), exact.len());
    assert!(exact.iter().all(|debt| expected.contains(debt)));
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    database.drop().await.unwrap();
}

#[test]
fn retirement_inventory_round_trips_exact_expected_groups_and_refuses_extra_fields() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let debts = empty_inventory(&mut original);
    let mut document = bson::serialize_to_document(&debts).unwrap();
    let read: ExpectedDebtGroups = bson::deserialize_from_document(document.clone()).unwrap();
    assert_eq!(read, debts);
    assert!(validate_expected_debts(&accepted, &read).is_ok());
    document.insert("other_obligation", Bson::Null);
    assert!(bson::deserialize_from_document::<ExpectedDebtGroups>(document).is_err());
}

#[test]
fn migrated_slot_release_remains_anchored_to_the_original_counter() {
    use crate::sandbox::native_retire::RetirementReceipt;
    use crate::store::native_retirement_action::transaction::slot_release_origin;
    let accepted = origin();
    let receipt = RetirementReceipt {
        sandbox_id: accepted.sandbox_id,
        owner: accepted.owner_id,
        op_id: accepted.op_id,
        op_fence: accepted.op_fence,
        accepted_at_ms: 1_000,
    };
    for counter in [Bson::Int32(19), Bson::Int64(19)] {
        let mut migrated = doc! {
            "status": "failed",
            "record": { "work": { "next_fence": counter } },
            "owner_slot_released": true,
        };
        let expected = doc! { "op_id": Bson::Null, "op_fence": 18_i64 };
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert(
            "quota_release_acknowledgement",
            doc! {
                "op_id": Bson::Null, "origin_fence": 18_i64,
            },
        );
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert("owner_slot_release_origin", expected.clone());
        migrated.insert("status", "retiring");
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert("owner_slot_released", false);
        assert!(slot_release_origin(&migrated, &receipt).is_err());
        migrated.insert("owner_slot_released", "true");
        assert!(slot_release_origin(&migrated, &receipt).is_err());
    }
}

impl MongoSandboxStore {
    pub(crate) async fn check_retirement_removal(
        &self,
        target: &crate::sandbox::native_retire::RetireTarget<'_>,
        now: Option<&str>,
    ) -> Result<bool, SandboxStoreError> {
        self.retirement_transaction(
            async |tx| {
                crate::store::sandbox_transactions::atomic_retire::retirement_allows_removal(
                    self, tx, target, now,
                )
                .await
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
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        let mut tx = self.client.start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut tx)
            .await
            .unwrap();
        let result = cma_am_mongo_primitives::guarded_update!(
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
            map_profile, BindingState, BindingWork, ProviderBinding, ProviderBindingStore,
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
        use layer2_core::sandbox::SandboxWorkStep;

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
        sandbox
            .work
            .schedule(SandboxWorkStep::None, sandbox.updated_at.clone());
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
