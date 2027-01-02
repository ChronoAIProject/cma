//! Real parent records for the context orchestration contract.
use super::*;

pub(crate) async fn parents() -> (Agent, Sandbox, Workspace, layer2_core::sandbox::Worktree) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("context-overlap", vec![]).await;
    let sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = harness
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    (agent, sandbox, workspace, worktree)
}

pub(in crate::sandbox) async fn unbound_worker() -> (Arc<AgentWorker>, Agent) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("inspection-correlation", vec![]).await;
    let mut sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = sandbox.revision;
    sandbox.runtime = None;
    sandbox.revision += 1;
    harness.store.save_sandbox(expected, sandbox).await.unwrap();
    (harness.worker, agent)
}

/// Run the real inspection path against an intentionally absent runtime.
pub(crate) async fn missing_runtime() -> (Arc<AgentWorker>, Agent) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("inspection-diagnostics", vec![]).await;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    (harness.worker, agent)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StartupPrompt {
    None,
    Api,
    Trigger,
    Onboarding,
}

pub(super) async fn admit_rollback_agent(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    client: &mongodb::Client,
    prompt: StartupPrompt,
) -> Agent {
    use layer2_core::profiles::content_digest;
    use layer2_core::resource_access::ResourceActor;

    const TEXT: &str = "Inspect the prepared workspace";
    let harness = &fixture.harness;
    let owner = harness.workspace.owner.clone();
    let mut profile = super::fixture_models::agent_profile(Vec::new());
    profile.digest = content_digest(&profile.content).unwrap();
    let mut request = AgentAdmission {
        binding: None,
        created_by: None,
        owner: owner.clone(),
        workspace_id: harness.workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile,
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Usage,
            RuntimeCapability::Interrupt,
        ]),
        title: None,
        first_message: None,
        origin: AgentOrigin::Manual,
        creation_key: "rollback-original".into(),
        event_at: rfc3339_at(SystemTime::now()),
    };
    if prompt == StartupPrompt::Onboarding {
        request.origin = AgentOrigin::Lifecycle {
            operation_id: "rollback-onboarding".into(),
        };
        request.creation_key = format!("lifecycle:{}", content_digest(&request.origin).unwrap());
        request.created_by = Some(ResourceActor::Human {
            subject: owner.clone(),
        });
    } else if prompt == StartupPrompt::Trigger {
        request.origin = AgentOrigin::Trigger {
            trigger_id: "trg_rollback_seed".into(),
            launch_id: "lch_rollback_seed".into(),
        };
        request.creation_key = format!(
            "trigger-profile:{}",
            content_digest(&request.origin).unwrap()
        );
    }
    if matches!(prompt, StartupPrompt::Api | StartupPrompt::Onboarding) {
        request.first_message =
            Some(FirstMessageRecord::new(&request.creation_key, TEXT, &request.event_at).unwrap());
    }
    let admitted = harness
        .store
        .admit_agent(request.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    if prompt != StartupPrompt::Trigger {
        return admitted;
    }
    let launch = super::startup_cases::retained_launch_for_first_prompt(
        client.clone(),
        fixture.database.name(),
        harness,
        &admitted,
        TEXT,
    )
    .await;
    request.origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    };
    request.creation_key = format!("trigger:{}", content_digest(&request.origin).unwrap());
    request.created_by = Some(ResourceActor::Trigger {
        subject: owner,
        launch_id: launch.id,
    });
    request.event_at = rfc3339_at(SystemTime::now());
    request.first_message =
        Some(FirstMessageRecord::new(&request.creation_key, TEXT, &request.event_at).unwrap());
    let reused = harness
        .store
        .admit_agent_reusing_profile(request)
        .await
        .unwrap();
    assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
    assert_eq!(reused.creation().agent.id, admitted.id);
    reused.creation().agent.clone()
}

pub(super) async fn exercise_startup_write_readback() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::store::agent_log_segments::startup_failure::tests::open_pin;
    use crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody;
    use crate::store::agent_ownership::MongoAgentOwnership;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("disposable failpoint-enabled replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::new(client.clone()).await;
    let agent = fixture.admit("startup-write-readback", None).await;
    let authority = fixture.authority(&agent).await;
    let store = fixture.harness.store.clone();
    let custody = Arc::new(MongoAgentStartupCustody::new(store.clone()));
    let agents = fixture.database.collection::<Document>("agents");
    let ownership = Arc::new(
        MongoAgentOwnership::open(&client, fixture.database.name())
            .await
            .unwrap(),
    );
    let writer =
        AgentStartupWrites::new(client.clone(), agents.clone(), custody.clone(), ownership);
    let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let placement = WorkScope {
        member_instance_id: "fixture-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: shard,
        placement_revision: 1,
    };
    let app = format!("c3-startup-readback-{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let fault_client = mongodb::Client::with_options(options).unwrap();
    let fault_rows = fault_client
        .database(fixture.database.name())
        .collection::<Document>("agents");
    let fault_ownership = Arc::new(
        MongoAgentOwnership::open(&fault_client, fixture.database.name())
            .await
            .unwrap(),
    );
    let fault_writer = AgentStartupWrites::new(
        fault_client.clone(),
        fault_rows.clone(),
        custody.clone(),
        fault_ownership,
    );
    let admin = client.database("admin");
    authority
        .run(async {
            let claim = store
                .claim_in(&placement, &candidate, SystemTime::now(), None)
                .await
                .map_err(|error| error.store_error)
                .unwrap()
                .unwrap();
            let state = fixture
                .harness
                .adapter
                .runtime_status(&fixture.harness.runtime)
                .await
                .unwrap();
            let context = OperationContext {
                sandbox_id: agent.sandbox_id.clone(),
                resource: OperationResource::Agent(agent.id.to_string()),
                lease: claim.lease.clone(),
                owner_epoch: claim.receiver_epoch.unwrap(),
                runtime_generation: state.generation,
                attempt: 0,
                quiescence_target: QuiescenceTarget::AgentSlot {
                    runtime_id: fixture.harness.runtime.0.clone(),
                    boot_id: state.boot_id.clone(),
                    slot: agent.id.to_string(),
                    authority_fence: claim.lease.op_fence,
                },
            };
            let current = || authority.is_current();
            let row_filter = doc! {"_id": agent.id.as_str()};
            let worktree = layer3_adapter::wire::v4::WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            };
            let (payload, _) = open_pin(&claim, &state, &worktree);
            let payload = mongodb::bson::deserialize_from_document(payload).unwrap();
            writer
                .pin_fixture_startup_open(&claim, &payload)
                .await
                .unwrap();
            fault_writer
                .pin_fixture_startup_open(&claim, &payload)
                .await
                .unwrap();
            let armed = admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": "alwaysOn",
                    "data": {"failCommands": ["commitTransaction"], "appName": &app,
                        "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                            "errmsg": "injected identical Open replay acknowledgement loss"}},
                })
                .await
                .unwrap();
            let count = armed
                .get_i64("count")
                .or_else(|_| armed.get_i32("count").map(i64::from))
                .expect("failpoint match count");
            let replay = fault_writer
                .pin_fixture_startup_open(&claim, &payload)
                .await;
            let entered = admin
                .run_command(doc! {
                    "waitForFailPoint": "failCommand",
                    "timesEntered": count + 1,
                    "maxTimeMS": 3_000,
                })
                .await;
            admin
                .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
                .await
                .unwrap();
            entered.expect("the identical replay commit must reach MongoDB");
            assert!(
                matches!(replay, Err(SandboxStoreError::Unavailable(_))),
                "{replay:?}"
            );
            writer
                .pin_fixture_startup_open(&claim, &payload)
                .await
                .unwrap();
            let expected = doc! {
                "startup_open_payload": {"rt_op_id": "fixture-open"},
                "startup_open_provenance": {"originating_fence": 1_i64},
            };
            for wrapped_field in [
                None,
                Some("startup_open_payload"),
                Some("startup_open_provenance"),
            ] {
                let mut contents = expected.clone();
                if let Some(field) = wrapped_field {
                    contents.insert(field, vec![expected[field].clone()]);
                }
                admin
                    .run_command(doc! {
                        "configureFailPoint": "failCommand", "mode": "alwaysOn",
                        "data": {"failCommands": ["commitTransaction"], "appName": &app,
                            "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                                "errmsg": "injected Open acknowledgement loss"}},
                    })
                    .await
                    .unwrap();
                let mut session = fault_client.start_session().await.unwrap();
                crate::store::start_transaction(&mut session).await.unwrap();
                let update = fault_rows
                    .update_one(row_filter.clone(), doc! {"$set": contents})
                    .session(&mut session)
                    .await
                    .unwrap();
                assert_eq!(update.matched_count, 1);
                let unknown = session.commit_guarded().await;
                let operation_time = session.operation_time();
                admin
                    .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
                    .await
                    .unwrap();
                assert!(unknown.is_err(), "the acknowledgement must be lost");
                assert!(
                    operation_time.is_some(),
                    "the unknown commit retains a causal anchor"
                );
                assert_eq!(
                    writer
                        .reconcile_open_for_test(&claim, &context, &current, expected.clone(), None)
                        .await,
                    Err(SandboxStoreError::Unavailable(
                        "Agent startup write outcome is unconfirmed".into()
                    ))
                );
                let observed = writer
                    .reconcile_open_for_test(
                        &claim,
                        &context,
                        &current,
                        expected.clone(),
                        operation_time,
                    )
                    .await;
                if wrapped_field.is_some() {
                    assert_eq!(
                        observed,
                        Err(SandboxStoreError::Unavailable(
                            "Agent startup write outcome is unconfirmed".into()
                        ))
                    );
                } else {
                    assert_eq!(observed, Ok(Confirmed::Replayed(())));
                }
            }
            agents
                .update_one(
                    row_filter.clone(),
                    doc! {
                        "$unset": {"startup_open_payload": "", "startup_open_provenance": "",
                            (crate::store::startup_open::RESOLVED_SKILLS): "",
                            (crate::store::startup_open::RECORD_SKILLS): ""},
                    },
                )
                .await
                .unwrap();
            let due = mongodb::bson::DateTime::now().timestamp_millis() + 1_000;
            assert_eq!(
                custody
                    .schedule_startup_hold(&claim, &context, due, &current)
                    .await
                    .unwrap(),
                Confirmed::Applied(())
            );
            let row = agents.find_one(row_filter.clone()).await.unwrap().unwrap();
            let hold = doc! {"_id": agent.id.as_str(), "revision": &row["revision"],
            "status": "starting", "startup_runtime_hold": &row["startup_runtime_hold"]};
            assert_eq!(
                custody
                    .reconcile_startup_hold(&claim, &hold, &current)
                    .await
                    .unwrap(),
                Some(Confirmed::Replayed(()))
            );
            let checks = AtomicUsize::new(0);
            let loses_scope = || checks.fetch_add(1, Ordering::SeqCst) == 0;
            assert_eq!(
                custody
                    .reconcile_startup_hold(&claim, &hold, &loses_scope)
                    .await
                    .unwrap(),
                Some(Confirmed::Superseded)
            );
            assert_eq!(checks.load(Ordering::SeqCst), 2);
            agents
                .update_one(row_filter, doc! {"$inc": {"op_lease.op_fence": 1_i64}})
                .await
                .unwrap();
            assert_eq!(
                custody
                    .reconcile_startup_hold(&claim, &hold, &current)
                    .await
                    .unwrap(),
                Some(Confirmed::StaleFence)
            );
        })
        .await
        .unwrap();
    fixture.database.drop().await.unwrap();
}
