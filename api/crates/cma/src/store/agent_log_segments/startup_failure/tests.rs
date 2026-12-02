use std::ops::AsyncFn;

use mongodb::bson::{doc, serialize_to_bson, Document};
use mongodb::{Client, Database};

use layer2_core::budget::{BudgetPolicy, BudgetSettings, OwnerBudgetPolicy, PlatformBudgetPolicy};
use layer2_core::sandbox::store::AgentStartupClaim;
use layer2_core::sandbox::{AgentLogKind, AgentStatus, SandboxEventKind, WorktreeStatus};
use layer2_core::SubjectId;

use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;

pub(crate) async fn configure_funding(database: &Database, owner: &SubjectId) {
    let settings = layer2_core::PlatformSettings {
        model_budget: BudgetSettings {
            enabled: true,
            platform: Some(PlatformBudgetPolicy {
                period_cap: 1_000_000,
                period_start: "2020-01-01T00:00:00Z".into(),
                period_end: "2099-01-01T00:00:00Z".into(),
                warning_percent: 80,
                stop_percent: 100,
                protected_reserve: 0,
                lag_allowance: 0,
                cloud: None,
            }),
            owners: vec![OwnerBudgetPolicy {
                owner: owner.clone(),
                policy: BudgetPolicy {
                    owner_day_limit: 1_000,
                    turn_limit: 100,
                    max_calls_per_turn: 10,
                    day_timezone: "UTC".into(),
                    input_token_units: 1,
                    output_token_units: 1,
                    max_unobserved_units: 1,
                    usage_timeout_seconds: 60,
                },
            }],
            default_policy: None,
            request_models: Vec::new(),
        },
        ..Default::default()
    };
    database
        .collection::<Document>("platform_settings")
        .replace_one(
            doc! {"_id": "platform"},
            doc! {
                "_id": "platform", "revision": 1_i64,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "settings": serialize_to_bson(&settings).unwrap(),
            },
        )
        .upsert(true)
        .await
        .unwrap();
}

pub(crate) async fn assert_publication(
    client: &Client,
    database: &str,
    claim: &AgentStartupClaim,
    published: bool,
) {
    use layer2_core::sandbox::store::{
        AgentLogStore as _, AgentStore as _, SandboxEventStore as _, WorktreeStore as _,
    };

    let store = crate::store::MongoSandboxStore::audit_handles(client, database);
    let db = client.database(database);
    let agent = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let tree = store
        .get_worktree(&claim.worktree.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (agent.status, tree.status),
        if published {
            (AgentStatus::Failed, WorktreeStatus::Removed)
        } else {
            (AgentStatus::Starting, WorktreeStatus::Creating)
        }
    );
    let row = db
        .collection::<Document>("agents")
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.contains_key(super::WITNESS), published);
    assert_eq!(row.contains_key("startup_open_payload"), !published);
    assert_eq!(row.contains_key("startup_open_provenance"), !published);
    let operation = doc! {
        "operation_id": &claim.lease.op_id,
        "op_fence": i64::try_from(claim.lease.op_fence).unwrap(),
        "observation_generation": i64::try_from(agent.revision).unwrap(),
    };
    assert_eq!(
        row.get_document(super::SETTLED_OPERATION).ok(),
        published.then_some(&operation)
    );
    assert_eq!(
        row.get_document("op_lease").unwrap().contains_key("op_id"),
        !published
    );

    let commands = db.collection::<Document>("agent_commands");
    if let Some(command) = &claim.first_command {
        let command = commands
            .find_one(doc! {"_id": command.envelope.command_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            command.get_str("status").unwrap(),
            if published {
                "failed"
            } else {
                "pending_startup"
            }
        );
        let holds = db.collection::<Document>("model_budget_reservations");
        let hold = holds
            .find_one(doc! {"_id": claim.first_command_hold.as_deref().expect("original hold")})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            hold.get_document("record")
                .unwrap()
                .get_document("reservation")
                .unwrap()
                .get_bool("settled")
                .unwrap(),
            published,
        );
    } else {
        assert!(claim.first_command_hold.is_none());
        assert_eq!(row.get("startup_command"), Some(&mongodb::bson::Bson::Null));
        assert_eq!(
            row.get("startup_command_hold"),
            Some(&mongodb::bson::Bson::Null)
        );
        assert_eq!(
            commands
                .count_documents(doc! {"agent_id": agent.id.as_str()})
                .await
                .unwrap(),
            0
        );
    }
    let logs = store
        .agent_log(&agent.id, claim.agent.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        logs.iter()
            .filter(|log| matches!(
                log.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed,
                }
            ))
            .count(),
        usize::from(published),
    );
    let events = store
        .sandbox_events(&agent.sandbox_id, 0, 30)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(
                |event| matches!(&event.kind, SandboxEventKind::AgentStatusChanged {
            agent_id, from: AgentStatus::Starting, to: AgentStatus::Failed,
        } if agent_id == &agent.id)
            )
            .count(),
        usize::from(published),
    );
}

pub(crate) async fn refuse_mismatched_open_pins(
    agents: &mongodb::Collection<Document>,
    custody: &super::MongoAgentStartupCustody,
    claim: &AgentStartupClaim,
    context: &crate::sandbox::worker::fenced_timeout::OperationContext,
    payload: &Document,
    provenance: &Document,
    current: &(dyn Fn() -> bool + Sync),
) {
    use layer2_core::sandbox::store::SandboxStoreError;
    let filter = doc! {"_id": claim.agent.id.as_str()};
    let mismatches: [(&str, mongodb::bson::Bson, mongodb::bson::Bson); 6] = [
        (
            "startup_open_provenance.runtime.boot_id",
            "different-boot".into(),
            provenance.get_document("runtime").unwrap()["boot_id"].clone(),
        ),
        (
            "startup_open_provenance.runtime.generation",
            99_i64.into(),
            provenance.get_document("runtime").unwrap()["generation"].clone(),
        ),
        (
            "startup_open_provenance.runtime.home_identity",
            "different-home".into(),
            provenance.get_document("runtime").unwrap()["home_identity"].clone(),
        ),
        (
            "startup_open_provenance.workspace_id",
            "different-workspace".into(),
            provenance["workspace_id"].clone(),
        ),
        (
            "startup_open_provenance.originating_fence",
            99_i64.into(),
            provenance["originating_fence"].clone(),
        ),
        (
            "startup_open_payload.resources.agent_id",
            "different-slot".into(),
            payload.get_document("resources").unwrap()["agent_id"].clone(),
        ),
    ];
    for (path, wrong, original) in mismatches {
        agents
            .update_one(filter.clone(), doc! {"$set": {(path): wrong}})
            .await
            .unwrap();
        assert!(
            matches!(
                custody.reserve_startup_purge(claim, context, current).await,
                Err(SandboxStoreError::Corrupt(_))
            ),
            "{path}"
        );
        let row = agents.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "starting");
        assert!(!row.contains_key("startup_purge_reservation"));
        agents
            .update_one(filter.clone(), doc! {"$set": {(path): original}})
            .await
            .unwrap();
    }
    agents
        .update_one(
            filter.clone(),
            doc! {"$unset": {"startup_open_provenance": ""}},
        )
        .await
        .unwrap();
    assert!(matches!(
        custody.reserve_startup_purge(claim, context, current).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    agents
        .update_one(
            filter,
            doc! {"$set": {"startup_open_provenance": provenance}},
        )
        .await
        .unwrap();
}

pub(crate) async fn transfer_rollback_custody(
    client: &Client,
    agents: &mongodb::Collection<Document>,
    claim: &mut AgentStartupClaim,
    context: &mut crate::sandbox::worker::fenced_timeout::OperationContext,
) {
    use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};

    let incumbent = claim.lease.clone();
    let successor = incumbent
        .reacquire_expired(incumbent.lease_until_ms)
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    crate::store::start_transaction(&mut session).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            agents,
            &mut session,
            claim.agent.id.as_str(),
            mongodb::bson::serialize_to_document(&successor).unwrap(),
            Document::new(),
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: successor.op_fence
        }
    );
    session.commit_guarded().await.unwrap();
    claim.lease = successor.clone();
    context.lease = successor;
    let QuiescenceTarget::AgentSlot {
        authority_fence, ..
    } = &mut context.quiescence_target
    else {
        unreachable!()
    };
    *authority_fence = context.lease.op_fence;
}

pub(crate) fn open_pin(
    claim: &AgentStartupClaim,
    state: &layer3_adapter::RuntimeStatus,
    worktree: &layer3_adapter::wire::v4::WorktreeTarget,
) -> (Document, Document) {
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
        RuntimeIdentity,
    };
    use layer3_adapter::AgentSlot;
    let workspace = worktree;
    let payload = OpenAgentCompletePayload {
        rt_op_id: claim
            .lease
            .effect_keys(claim.agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        resources: AgentResourcePlan {
            agent_id: AgentSlot::new(claim.agent.id.as_str()),
            worktree: workspace.clone(),
            base: claim.workspace.resolved_commit.clone().unwrap(),
            files: Vec::new(),
            symlinks: Vec::new(),
            skills: Vec::new(),
        },
        launch: AgentProcessPlan {
            program: "fixture".into(),
            args: Vec::new(),
            env: Default::default(),
        },
    };
    let provenance = MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: state.sandbox_id.clone(),
            generation: state.generation,
            home_identity: state.home_identity.clone(),
            boot_id: state.boot_id.clone(),
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    };
    let payload = mongodb::bson::serialize_to_document(&payload).unwrap();
    let provenance = mongodb::bson::serialize_to_document(&provenance).unwrap();
    (payload, provenance)
}

pub(crate) async fn check_binding_changes(
    database: &Database,
    claim: &AgentStartupClaim,
    check: impl AsyncFn(),
) {
    use crate::store::trigger_first_messages::{COLLECTION, FIELD};
    let Some(binding) = super::binding(&claim.agent) else {
        return;
    };
    let agents = database.collection::<Document>("agents");
    let filter = doc! {"_id": claim.agent.id.as_str()};
    let valid = mongodb::bson::serialize_to_document(binding).unwrap();
    let mut mismatched = valid.clone();
    mismatched.insert("queue_deadline", "2099-01-01T00:00:00Z");
    for change in [
        doc! {"$unset": {FIELD: ""}},
        doc! {"$set": {FIELD: mismatched}},
    ] {
        agents.update_one(filter.clone(), change).await.unwrap();
        check().await;
        agents
            .update_one(filter.clone(), doc! {"$set": {FIELD: &valid}})
            .await
            .unwrap();
    }
    let associations = database.collection::<Document>(COLLECTION);
    let association = associations
        .find_one_and_delete(doc! {"_id": binding.document_key()})
        .await
        .unwrap()
        .expect("permanent startup binding");
    check().await;
    associations.insert_one(association).await.unwrap();
}

pub(crate) async fn check_omitted_command(
    client: &Client,
    database: &str,
    claim: &AgentStartupClaim,
    publish: impl AsyncFn(
        &AgentStartupClaim,
    ) -> Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    >,
) {
    use layer2_core::sandbox::store::SandboxStoreError;
    let db = client.database(database);
    let before = startup_rows(&db, claim).await;
    let mut invalid = claim.clone();
    invalid.first_command_hold = Some("different-claim".into());
    assert_eq!(publish(&invalid).await, Err(SandboxStoreError::Conflict));
    assert_eq!(startup_rows(&db, claim).await, before);
    invalid.first_command = None;
    invalid.first_command_hold = None;
    assert_eq!(publish(&invalid).await, Err(SandboxStoreError::Conflict));
    assert_eq!(startup_rows(&db, claim).await, before);
}

async fn startup_rows(db: &Database, claim: &AgentStartupClaim) -> Vec<Vec<Document>> {
    use futures_util::TryStreamExt as _;

    let agent = claim.agent.id.as_str();
    let mut rows = Vec::new();
    for (collection, filter) in [
        ("agents", doc! {"_id": agent}),
        ("worktrees", doc! {"_id": claim.worktree.id.as_str()}),
        ("agent_log", doc! {"agent_id": agent}),
        (
            "sandbox_events",
            doc! {"sandbox_id": claim.sandbox.id.as_str()},
        ),
        ("agent_commands", doc! {"agent_id": agent}),
        (
            "model_budget_reservations",
            doc! {"_id": claim.first_command_hold.as_deref().unwrap()},
        ),
    ] {
        let matched: Vec<Document> = db
            .collection::<Document>(collection)
            .find(filter)
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        rows.push(matched);
    }
    assert!(rows.iter().all(|collection| !collection.is_empty()));
    rows
}

pub(crate) async fn check_replay_funding(
    database: &Database,
    claim: &AgentStartupClaim,
    check: impl AsyncFn(),
) {
    use mongodb::bson::Bson;
    let agents = database.collection::<Document>("agents");
    let filter = doc! {"_id": claim.agent.id.as_str()};
    let original = serialize_to_bson(&claim.first_command_hold).unwrap();
    let contradictory = match original {
        Bson::Null => Bson::String("unexpected-funding".into()),
        _ => Bson::Null,
    };
    agents
        .update_one(
            filter.clone(),
            doc! {"$set": {"startup_command_hold": contradictory}},
        )
        .await
        .unwrap();
    check().await;
    agents
        .update_one(filter, doc! {"$set": {"startup_command_hold": original}})
        .await
        .unwrap();
}
