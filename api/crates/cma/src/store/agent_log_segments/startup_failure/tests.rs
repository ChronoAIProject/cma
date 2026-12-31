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
    let mut expected_first = claim.agent.conversation.first_message.clone();
    if published {
        if let Some(first) = &mut expected_first {
            first.fail_startup(agent.updated_at.clone()).unwrap();
        }
    }
    assert_eq!(
        agent.conversation.first_message, expected_first,
        "confirmed purge must settle the original retained first message"
    );
    let record: layer2_core::sandbox::Agent =
        mongodb::bson::deserialize_from_bson(row["record"].clone()).unwrap();
    assert_eq!(
        record
            .conversation
            .first_message
            .as_ref()
            .map(|first| first.state),
        expected_first.as_ref().map(|first| first.state),
        "the failed first message must be committed with the Agent"
    );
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
    use cma_core_store::guarded::{preempt_with_fence, PreemptionOutcome};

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

pub(super) fn synthetic_purge_claim_and_context(
    member: &str,
) -> (
    AgentStartupClaim,
    crate::sandbox::worker::fenced_timeout::OperationContext,
) {
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::{RuntimeBinding, SandboxHome};

    let mut sandbox = crate::store::agent_access_tools::fixtures::sandbox("purge-deadline");
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "purge-runtime".into(),
        runtime_version: "retained-image".into(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
        bound_at: crate::store::agent_access_tools::fixtures::NOW.into(),
    });
    sandbox.lifecycle.runtime_generation_high_water = 1;
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "purge-home".into(),
            capacity_gib: 8,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "purge-home-pvc".into(),
        storage_generation: "purge-home-uid".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    let workspace =
        crate::store::agent_access_tools::fixtures::workspace(&sandbox, "purge-deadline");
    let creation =
        crate::store::agent_access_tools::fixtures::admission(&workspace, "purge-deadline")
            .materialize(&workspace)
            .unwrap();
    let mut agent = creation.agent;
    let mut lease = ActiveOpLease::successor(
        None,
        crate::store::agents::startup_operation_id(
            &agent.origin,
            &agent.owner,
            &agent.creation_key,
        ),
        MajorOpKind::StartAgent,
        member.to_owned(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    agent.hydrate_operation_lease(Some(lease.clone()));
    let context = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Agent(agent.id.to_string()),
        lease: lease.clone(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 1,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: "purge-runtime".into(),
            boot_id: "b".repeat(32),
            slot: agent.id.to_string(),
            authority_fence: lease.op_fence,
        },
    };
    let claim = AgentStartupClaim {
        lease,
        receiver_epoch: Some(1),
        agent,
        sandbox,
        sandbox_fence: Some(1),
        workspace,
        workspace_fence: Some(1),
        worktree: creation.worktree,
        first_command: None,
        first_command_hold: None,
        startup_open_payload: None,
    };
    (claim, context)
}

#[tokio::test]
async fn delayed_db_purge_reservation_returns_and_releases_member_permit_within_deadline() {
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::Instant;

    const MEMBER: &str = "purge-deadline-member";
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = crate::store::MongoSandboxStore::audit_handles(&client, "cma_purge_deadline_unit")
        .enable_agent_ownership_with_admission(MEMBER.into(), true)
        .await
        .unwrap();
    let ownership = store.agent_ownership.as_ref().unwrap().clone();
    let custody = super::MongoAgentStartupCustody::new(Arc::new(store))
        .with_deadline_for_test(Duration::from_millis(80));
    let (claim, context) = synthetic_purge_claim_and_context(MEMBER);
    let current = || true;

    let started = Instant::now();
    let result = custody
        .reserve_startup_purge(&claim, &context, &current)
        .await;
    let elapsed = started.elapsed();
    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
    assert!(
        elapsed < Duration::from_secs(1),
        "delayed DB must not hold reserve_startup_purge past original deadline: elapsed={elapsed:?}"
    );
    let permit = ownership
        .admit_member_write(MEMBER, Instant::now() + Duration::from_millis(50), "renew")
        .await
        .expect("member permit must be released within the original deadline");
    assert!(permit.is_some());
}

#[tokio::test]
async fn reconcile_reservation_rejects_expired_or_delayed_db_without_authorizing_purge() {
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::time::Duration;
    use tokio::time::Instant;

    const MEMBER: &str = "purge-witness-member";
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = crate::store::MongoSandboxStore::audit_handles(&client, "cma_purge_witness_unit");
    let (claim, context) = synthetic_purge_claim_and_context(MEMBER);
    let current = || true;
    let rollback = super::Rollback(super::StartupCustody {
        claim: &claim,
        context: &context,
        scope_is_current: &current,
    });
    let bound = rollback.reservation().unwrap();

    // Exhausted original deadline must immediately refuse Purge authorization.
    let expired = rollback
        .reconcile_reservation(&store, &bound, Instant::now())
        .await;
    assert!(matches!(expired, Err(SandboxStoreError::Unavailable(_))));

    // Delayed DB witness lookup must return within the original deadline and never authorize Purge.
    let started = Instant::now();
    let delayed = rollback
        .reconcile_reservation(&store, &bound, Instant::now() + Duration::from_millis(80))
        .await;
    let elapsed = started.elapsed();
    assert!(matches!(delayed, Err(SandboxStoreError::Unavailable(_))));
    assert!(
        elapsed < Duration::from_secs(1),
        "witness lookup must enforce original deadline: elapsed={elapsed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn member_permit_released_immediately_when_in_flight_purge_attempt_hits_deadline() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use crate::store::transaction_terminal::{with_member_permit, AdmittedTransaction};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::{timeout_at, Instant};

    let admission = Arc::new(MemberAdmission::new("member-purge".into()));
    let budget = Duration::from_millis(120);
    let started = Instant::now();
    let deadline = started + budget;

    let permit = admission
        .admit_member("member-purge", deadline, "startup_purge_reserve")
        .await
        .unwrap();
    let queued = admission.admit_member(
        "member-purge",
        started + Duration::from_secs(5),
        "start_agent",
    );
    tokio::pin!(queued);
    assert!(futures_util::poll!(&mut queued).is_pending());

    let fake_session = mongodb::bson::doc! {"id": "delayed-purge-session"};
    let guard = AdmittedTransaction::with_permits_for_test(vec![permit], fake_session);
    let timed_out = with_member_permit(Some(guard), async {
        timeout_at(deadline, tokio::time::sleep(Duration::from_secs(10)))
            .await
            .is_err()
    })
    .await;
    assert!(timed_out);
    assert_eq!(started.elapsed(), budget);

    // Sibling waiter acquires the member permit immediately at the deadline cutoff.
    let next = queued.await;
    assert!(next.is_ok());
    assert_eq!(started.elapsed(), budget);
}

pub(super) fn synthetic_purge_proof(
    claim: &AgentStartupClaim,
    context: &super::OperationContext,
) -> super::StartupRollbackProof {
    use super::StartupRollbackProof;
    use crate::sandbox::worker::fenced_timeout::{
        QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    };
    StartupRollbackProof::Purged(
        QuiescenceProof::confirm(
            context,
            QuiescenceEvidence::AgentSlot {
                authority: QuiescenceAuthority {
                    action_key: context.quiescence_key().as_str().into(),
                    runtime_generation: context.runtime_generation,
                    owner_member: context.lease.owner_member.clone(),
                    owner_epoch: context.owner_epoch,
                },
                runtime_id: "purge-runtime".into(),
                boot_id: "b".repeat(32),
                slot: claim.agent.id.to_string(),
                authority_fence: claim.lease.op_fence + 1,
                surviving_processes: 0,
            },
        )
        .unwrap(),
    )
}

#[tokio::test]
async fn saturated_quarantine_capacity_fails_purge_reservation_within_deadline_and_recovers() {
    use crate::sandbox::worker::fenced_timeout::RollbackCause;
    use crate::store::transaction_terminal::{KillHook, QuarantineCapacity, QuarantinedSession};
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::Duration;
    use tokio::sync::{watch, Notify};
    use tokio::time::Instant;

    const MEMBER: &str = "purge-quarantine-cap-member";
    const CAPACITY: usize = 2;
    let options = mongodb::options::ClientOptions::parse("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let client = Client::with_options(options.clone()).unwrap();
    let started_kills = Arc::new(AtomicUsize::new(0));
    let both_stalled = Arc::new(Notify::new());
    let (release_tx, release_rx) = watch::channel(false);
    let hook_started = Arc::clone(&started_kills);
    let hook_both = Arc::clone(&both_stalled);
    let hook: KillHook = Arc::new(move |_client, _lsid| {
        let started = Arc::clone(&hook_started);
        let both = Arc::clone(&hook_both);
        let mut release = release_rx.clone();
        Box::pin(async move {
            if started.fetch_add(1, Ordering::SeqCst) + 1 == CAPACITY {
                both.notify_one();
            }
            let _ = release.wait_for(|&released| released).await;
            Ok(())
        })
    });
    let quarantine = Arc::new(
        QuarantineCapacity::for_test_with_options(CAPACITY, Duration::from_secs(10), options)
            .with_kill_hook_for_test(hook),
    );
    let store = crate::store::MongoSandboxStore::audit_handles(&client, "cma_purge_quarantine_cap")
        .enable_agent_ownership_with_admission(MEMBER.into(), true)
        .await
        .unwrap()
        .with_transaction_quarantine(Arc::clone(&quarantine));
    let ownership = store.agent_ownership.as_ref().unwrap().clone();
    // Use the full 2s store deadline so any blocking wait would be caught.
    let custody = Arc::new(
        super::MongoAgentStartupCustody::new(Arc::new(store))
            .with_deadline_for_test(Duration::from_secs(2)),
    );
    let (claim, context) = synthetic_purge_claim_and_context(MEMBER);
    let proof = synthetic_purge_proof(&claim, &context);
    let mut hold_claim = claim.clone();
    hold_claim.lease.phase = OpExecPhase::Executing;
    let mut hold_context = context.clone();
    hold_context.lease.phase = OpExecPhase::Executing;
    let current: &(dyn Fn() -> bool + Sync) = &|| true;

    crate::store::transaction_terminal::join_cleanup(async {
        // Fill both cleanup slots with stalled killSessions tasks.
        for _ in 0..CAPACITY {
            let slot = quarantine.try_reserve().unwrap();
            let epoch = quarantine.checkout_client().unwrap();
            let raw = epoch.client().start_session().await.unwrap();
            let (mut session, scope) = QuarantinedSession::new(raw, epoch, slot);
            scope
                .run(async {
                    session.arm();
                    session.quarantine();
                })
                .await;
        }
        if started_kills.load(Ordering::SeqCst) < CAPACITY {
            both_stalled.notified().await;
        }
        assert_eq!(quarantine.retained_sessions(), CAPACITY);
        assert_eq!(quarantine.active_cleanup_tasks(), CAPACITY);
        assert_eq!(quarantine.available_slots(), 0);

        // Excess rollback/hold callers fail immediately with the distinct
        // TransactionCleanupCapacityExhausted error without waiting 2s or
        // hoarding MemberPermits.
        let started = Instant::now();
        let results = futures_util::future::join_all((0..4).map(|_| {
            let custody = Arc::clone(&custody);
            let claim = &claim;
            let context = &context;
            async move { custody.reserve_startup_purge(claim, context, current).await }
        }))
        .await;
        let publish = custody
            .publish_failed_startup(&claim, &context, &proof, RollbackCause::EffectRefused, current)
            .await;
        let hold = custody
            .schedule_startup_hold(
                &hold_claim,
                &hold_context,
                hold_claim.lease.deadline_at_ms,
                current,
            )
            .await;
        let elapsed = started.elapsed();
        let reserve_errors: Vec<_> = results.iter().map(|r| r.as_ref().err()).collect();
        assert!(
            results
                .iter()
                .all(|result| matches!(result, Err(SandboxStoreError::TransactionCleanupCapacityExhausted))),
            "saturated quarantine capacity must reject excess reserve_startup_purge callers with TransactionCleanupCapacityExhausted: {reserve_errors:?}"
        );
        assert!(
            matches!(
                publish,
                Err(SandboxStoreError::TransactionCleanupCapacityExhausted)
            ),
            "saturated quarantine capacity must reject publish_failed_startup with TransactionCleanupCapacityExhausted: {publish:?}"
        );
        assert!(
            matches!(
                hold,
                Err(SandboxStoreError::TransactionCleanupCapacityExhausted)
            ),
            "saturated quarantine capacity must reject schedule_startup_hold with TransactionCleanupCapacityExhausted: {hold:?}"
        );
        assert!(
            elapsed < Duration::from_millis(200),
            "excess callers must fail immediately without waiting out 2s deadline: elapsed={elapsed:?}"
        );
        assert_eq!(quarantine.peak_retained_sessions(), CAPACITY);
        assert_eq!(quarantine.peak_cleanup_tasks(), CAPACITY);
        let permit = ownership
            .admit_member_write(MEMBER, Instant::now() + Duration::from_millis(50), "renew")
            .await
            .expect("MemberPermit must remain promptly acquirable while cleanup is saturated");
        assert!(permit.is_some());
        drop(permit);

        let _ = release_tx.send(true);
    })
    .await;

    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.available_slots(), CAPACITY);
    assert!(quarantine.try_reserve().is_ok());
}

#[tokio::test]
async fn sixty_four_ambiguous_kills_reclaim_capacity_for_startup_rollback_immediately() {
    use crate::store::transaction_terminal::{
        KillHook, QuarantineCapacity, QuarantinedSession, DEFAULT_QUARANTINE_CAPACITY,
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    use std::sync::Arc;
    use std::time::Duration;

    const MEMBER: &str = "purge-64-kills-member";
    let options = mongodb::options::ClientOptions::parse("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let client = Client::with_options(options.clone()).unwrap();
    let hook: KillHook = Arc::new(|_client, _lsid| {
        Box::pin(async {
            Err(mongodb::error::Error::custom(
                "injected ambiguous killSessions failure",
            ))
        })
    });
    let quarantine = Arc::new(
        QuarantineCapacity::for_test_with_options(
            DEFAULT_QUARANTINE_CAPACITY,
            Duration::from_millis(100),
            options,
        )
        .with_kill_hook_for_test(hook),
    );
    let store = crate::store::MongoSandboxStore::audit_handles(&client, "cma_purge_64_kills")
        .enable_agent_ownership_with_admission(MEMBER.into(), true)
        .await
        .unwrap()
        .with_transaction_quarantine(Arc::clone(&quarantine));
    let custody = super::MongoAgentStartupCustody::new(Arc::new(store))
        .with_deadline_for_test(Duration::from_millis(80));
    let (claim, context) = synthetic_purge_claim_and_context(MEMBER);
    let current = || true;

    for idx in 0..DEFAULT_QUARANTINE_CAPACITY {
        crate::store::transaction_terminal::join_cleanup(async {
            let slot = quarantine
                .try_reserve()
                .expect("ambiguous kill must reclaim cleanup slot immediately");
            let epoch = quarantine.checkout_client().unwrap();
            let raw = epoch.client().start_session().await.unwrap();
            let (mut session, scope) = QuarantinedSession::new(raw, epoch, slot);
            scope
                .run(async {
                    session.arm();
                    if idx % 2 == 0 {
                        drop(session);
                    } else {
                        session.quarantine();
                    }
                })
                .await;
        })
        .await;
    }

    assert_eq!(quarantine.available_slots(), DEFAULT_QUARANTINE_CAPACITY);
    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.epoch_rotations(), DEFAULT_QUARANTINE_CAPACITY);
    assert_eq!(
        quarantine.current_epoch(),
        Some((DEFAULT_QUARANTINE_CAPACITY + 1) as u64)
    );
    assert_eq!(quarantine.retired_clients(), DEFAULT_QUARANTINE_CAPACITY);

    // Immediately after 64 ambiguous kills (no TTL wait), startup rollback
    // admission succeeds and reaches the driver instead of returning
    // TransactionCleanupCapacityExhausted.
    let result = crate::store::transaction_terminal::join_cleanup(
        custody.reserve_startup_purge(&claim, &context, &current),
    )
    .await;
    let error = result.err();
    assert!(
        !matches!(
            error,
            Some(SandboxStoreError::TransactionCleanupCapacityExhausted)
        ),
        "startup rollback must not be blocked by cleanup capacity after 64 ambiguous kills: {error:?}"
    );
    assert_eq!(quarantine.available_slots(), DEFAULT_QUARANTINE_CAPACITY);
}
