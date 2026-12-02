use super::*;

pub(super) async fn assert_foreign_workspace_settles_startup() {
    assert_settlement(false).await;
    assert_settlement(true).await;
    assert_trigger_settlement().await;
}

async fn assert_settlement(onboarding: bool) {
    use crate::store::agent_admission::mongo_integration_tests::{
        c3b_native_startup_fixture, c3b_onboarding_startup_fixture,
    };
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::store::{
        AgentWorkDiscovery, SandboxEventStore, StartupWorkFilter, WorktreeStore,
    };
    use layer2_core::sandbox::{AgentLogKind, AgentOrigin, FirstMessageDelivery, SandboxEventKind};

    let (client, name, store, admission, command_id) = if onboarding {
        c3b_onboarding_startup_fixture("foreign_workspace_onboarding").await
    } else {
        c3b_native_startup_fixture("foreign_workspace").await
    };
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let lease = agent.operation_lease().unwrap().clone();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original = store.get_command(&command_id).await.unwrap().unwrap();
    let budget_id = format!("command:{command_id}");
    let hold = store
        .model_budget
        .find_one(doc! {"_id": &budget_id})
        .await
        .unwrap();
    if let Some(hold) = &hold {
        assert!(!hold
            .get_document("record")
            .unwrap()
            .get_document("reservation")
            .unwrap()
            .get_bool("settled")
            .unwrap());
    }

    let mut older = admission.clone();
    older.agent_id = layer2_core::AgentId::generate();
    older.worktree_id = layer2_core::WorktreeId::generate();
    older.origin = AgentOrigin::Manual;
    older.creation_key = "older-foreign-startup".into();
    older.first_message = None;
    store.admit_agent(older.clone()).await.unwrap();
    store.agents.update_one(doc! {"_id": older.agent_id.as_str()},
        doc! {"$set": {"work_ready_at": "2026-09-05T00:00:00Z", "record.work.ready_at": "2026-09-05T00:00:00Z"}},
    ).await.unwrap();
    set_tree_field(&store, &older.worktree_id, "status", "ready", true).await;

    store
        .workspaces
        .update_one(
            doc! {"_id": agent.workspace_id.as_str()},
            doc! {"$set": {"owner": "foreign-owner", "record.owner": "foreign-owner"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 1,
    };
    let (pending_ready, pending_record) = store
        .agents
        .find_one(doc! {"_id": older.agent_id.as_str()})
        .await
        .unwrap()
        .map(|row| (row.get_str("work_ready_at").unwrap().to_owned(), row))
        .unwrap();
    assert!(pending_ready.as_str() < agent.work.ready_at.as_str());
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("expected exactly one startup candidate");
    };
    assert_eq!(candidate.id, agent.id);
    let wrong = WorkScope {
        placement_revision: 2,
        ..scope
    };
    assert!(store
        .claim_in(&wrong, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );
    // First exercise a Ready Worktree on the earlier candidate. Then use a
    // Creating Worktree with a real preparation receipt, which is also ineligible.
    set_tree_field(&store, &older.worktree_id, "status", "creating", true).await;
    let receipt = layer2_core::sandbox::AgentWorkReceipt {
        effect: layer2_core::sandbox::AgentEffect::AddWorktree,
        operation_id: "fixture-preparation-operation".into(),
        request_sha256: "a".repeat(64),
        completed_at: older.event_at.clone(),
    };
    store.agents.update_one(doc! {"_id": older.agent_id.as_str()},
        doc! {"$set": {"record.work.receipts": [mongodb::bson::serialize_to_bson(&receipt).unwrap()]}},
    ).await.unwrap();
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert_eq!(page.candidates.as_slice(), std::slice::from_ref(candidate));

    let matching = workspace.resolved_commit.as_ref().unwrap();
    for (base, revision, discoverable) in [
        ("conflicting-fixture-base", None, false),
        (matching.as_str(), Some(agent.revision), true),
        ("", Some(agent.revision + 1), true),
    ] {
        set_tree_field(&store, &tree.id, "base_commit", base, false).await;
        let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
        assert_eq!(!page.candidates.is_empty(), discoverable);
        assert!(store
            .claim_in(&scope, candidate, now, revision)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
        assert_eq!(
            store.get_command(&command_id).await.unwrap().as_ref(),
            Some(&original)
        );
    }
    let publication_base = if onboarding {
        String::new()
    } else {
        tree.base_commit.clone()
    };
    set_tree_field(&store, &tree.id, "base_commit", &publication_base, false).await;
    let revision = onboarding.then_some(agent.revision);
    for _ in 0..2 {
        assert!(store
            .claim_in(&scope, candidate, now, revision)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
    }
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let failed = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_lineage_invalid"
    );
    assert_eq!(failed.operation_fence(), lease.op_fence);
    assert!(failed.operation_lease().is_none());
    assert!(failed.work.receipts.is_empty());
    assert_eq!(
        failed.conversation.last_seq,
        agent.conversation.last_seq + if onboarding { 2 } else { 1 }
    );
    let mut expected_tree = tree;
    expected_tree.base_commit = publication_base;
    assert_eq!(
        reopened.get_worktree(&agent.worktree_id).await.unwrap(),
        Some(expected_tree)
    );
    assert_eq!(
        store.get_workspace(&agent.workspace_id).await.unwrap(),
        Some(workspace)
    );
    let command = reopened.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(command.status, AgentResponseStatus::Failed);
    assert_eq!(command.receipt, original.receipt);
    assert!(command.work.dispatch.is_none());
    if hold.is_some() {
        let reservation = reopened
            .model_budget
            .find_one(doc! {"_id": &budget_id})
            .await
            .unwrap()
            .unwrap();
        assert!(reservation
            .get_document("record")
            .unwrap()
            .get_document("reservation")
            .unwrap()
            .get_bool("settled")
            .unwrap());
    }
    let logs = reopened
        .agent_log(&agent.id, agent.conversation.last_seq, 4)
        .await
        .unwrap();
    assert!(
        matches!(&logs[0].kind, AgentLogKind::InitialPreparationFailed { failure, .. }
        if failure.class == "agent_lineage_invalid")
    );
    if onboarding {
        let first = failed.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert!(first.common_binding.as_ref().unwrap().is_onboarding());
        assert!(matches!(
            logs[1].kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            }
        ));
    }
    let events = reopened
        .sandbox_events(&agent.sandbox_id, 0, 16)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
        SandboxEventKind::AgentStatusChanged { agent_id, from: AgentStatus::Starting,
            to: AgentStatus::Failed } if *agent_id == agent.id))
            .count(),
        1
    );
    let earlier_after = reopened
        .agents
        .find_one(doc! {"_id": older.agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        earlier_after.get("op_lease"),
        pending_record.get("op_lease")
    );
    assert_eq!(earlier_after.get_str("status").unwrap(), "starting");
    assert!(store
        .due_in(&scope, now, None, 1, filter)
        .await
        .unwrap()
        .candidates
        .is_empty());
    client.database(&name).drop().await.unwrap();
}

async fn set_tree_field(
    store: &MongoSandboxStore,
    tree: &layer2_core::WorktreeId,
    field: &str,
    value: &str,
    mirrored: bool,
) {
    let mut fields = doc! {format!("record.{field}"): value};
    if mirrored {
        fields.insert(field, value);
    }
    store
        .worktrees
        .update_one(doc! {"_id": tree.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
}

async fn assert_trigger_settlement() {
    use crate::store::trigger_definitions::integration_tests::{seeded, trigger};
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::profiles::{AgentProfileSnapshot, AgentProfileStore};
    use layer2_core::resource_access::{ResourceAccessStore, ResourceActor};
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::store::{
        AgentAdmission, AgentAdmissionStore, AgentWorkDiscovery, SandboxEventStore,
        StartupWorkFilter,
    };
    use layer2_core::sandbox::{
        AgentLogKind, AgentOrigin, FirstMessageDelivery, FirstMessageRecord, RuntimeBinding,
        SandboxEventKind,
    };
    use layer2_core::trigger_domain::{
        Launch, LaunchAdmission, LaunchAuthorityClass, LaunchEventKind, LaunchResolution,
        LaunchSeed, LaunchStore, LaunchTrustManifest, RequirementsSnapshot, ResolvedResource,
        ReviewRequirements, TriggerId, TriggerStore,
    };

    let seed = seeded("foreign_workspace_trigger").await;
    let (store, target) =
        crate::store::sandbox_mongo_integration_tests::resource_access_tests::fixture(
            &seed.client,
            &seed.database,
        )
        .await;
    let lineage = store
        .resource_access_snapshot(&target)
        .await
        .unwrap()
        .lineage;
    let mut sandbox = lineage.sandbox;
    let mut workspace = lineage.workspace.unwrap();
    let at = layer2_core::now_rfc3339();
    let revision = sandbox.revision;
    sandbox.revision += 1;
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_id: "trigger-fixture-runtime".into(),
        runtime_version: "fixture".into(),
        provision_generation: Some(1),
        bound_at: at.clone(),
    });
    crate::store::agent_admission::commit::attach_startup_fixture_home(&mut sandbox);
    store.save_sandbox(revision, sandbox.clone()).await.unwrap();
    let revision = workspace.revision;
    workspace.next_worktree_number += 1;
    workspace.revision += 1;
    store
        .save_workspace(revision, workspace.clone())
        .await
        .unwrap();

    let definition_id = TriggerId("trg_foreign_workspace".into());
    seed.store
        .create_trigger(trigger(definition_id.as_str(), &seed.owner, &seed.target))
        .await
        .unwrap();
    let public = seed
        .store
        .publish_trigger(&definition_id, &seed.owner, 1, at.clone())
        .await
        .unwrap();
    let launch = Launch::new(LaunchSeed {
        trigger_id: definition_id,
        revision_digest: public.revision.digest.clone(),
        public_id: public.public_id.clone(),
        owner: sandbox.owner.clone(),
        authority: LaunchAuthorityClass::SandboxCreator,
        placement_id: None,
        referrer_origin: None,
        requirements: RequirementsSnapshot {
            services: vec![],
            checked_at: at.clone(),
        },
        review: ReviewRequirements {
            needs: vec![],
            can_start_now: true,
        },
        trust: LaunchTrustManifest::none(),
        resolution: LaunchResolution {
            sandbox: ResolvedResource::Reused(sandbox.id.clone()),
            workspace: ResolvedResource::Reused(workspace.id.clone()),
            ..LaunchResolution::pending()
        },
        has_first_message: true,
        command_key_hash: "a".repeat(64),
        command_fingerprint: "b".repeat(64),
        created_at: at.clone(),
    })
    .unwrap();
    seed.store
        .admit_launch(LaunchAdmission {
            launch: launch.clone(),
            trigger: public,
            events: vec![LaunchEventKind::Created],
        })
        .await
        .unwrap();
    let profile = seed
        .profiles
        .agent_profile_revision(
            &seed.target.agent_profile.id,
            seed.target.agent_profile.revision,
        )
        .await
        .unwrap()
        .unwrap();
    let origin = AgentOrigin::Trigger {
        trigger_id: launch.trigger_id.to_string(),
        launch_id: launch.id.to_string(),
    };
    let key = format!(
        "trigger:{}",
        layer2_core::profiles::content_digest(&origin).unwrap()
    );
    let input = AgentAdmission {
        binding: None,
        created_by: Some(ResourceActor::Trigger {
            subject: launch.owner.clone(),
            launch_id: launch.id.clone(),
        }),
        owner: launch.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: layer2_core::AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        profile: AgentProfileSnapshot::from(&profile),
        capabilities: layer2_core::RuntimeCapabilities::new([
            layer2_core::RuntimeCapability::Conversation,
        ]),
        title: None,
        first_message: Some(FirstMessageRecord::new(&key, "Inspect the project", &at).unwrap()),
        origin,
        creation_key: key,
        event_at: at,
    };
    let created = store.admit_agent(input).await.unwrap();
    let agent = &created.creation().agent;
    let first = agent.conversation.first_message.as_ref().unwrap();
    let receipt = first.common_binding.as_ref().unwrap().receipt();
    let id = &receipt.envelope.command_id;
    assert_eq!(
        store.get_command(id).await.unwrap().unwrap().status,
        AgentResponseStatus::Queued
    );
    store.workspaces.update_one(doc! {"_id": workspace.id.as_str()},
        doc! {"$set": {"owner": "foreign-trigger-owner", "record.owner": "foreign-trigger-owner"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
    ).await.unwrap();

    let scope = WorkScope {
        member_instance_id: "fixture-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[layer2_core::sandbox_shard_id(sandbox.id.as_str())],
        placement_revision: 1,
    };
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let now = std::time::SystemTime::now();
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("expected one Trigger startup")
    };
    assert_eq!(candidate.id, agent.id);
    for _ in 0..2 {
        assert!(store
            .claim_in(&scope, candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
    }
    let reopened = MongoSandboxStore::open(&seed.client, &seed.database)
        .await
        .unwrap();
    let failed = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert!(failed.operation_lease().is_none());
    let first = failed.conversation.first_message.as_ref().unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Failed);
    assert_eq!(
        first.common_binding.as_ref().unwrap().launch_id(),
        Some(&launch.id)
    );
    let command = reopened.get_command(id).await.unwrap().unwrap();
    assert_eq!(&command.receipt, receipt);
    assert_eq!(command.status, AgentResponseStatus::Failed);
    assert!(command.work.dispatch.is_none());
    let logs = reopened
        .agent_log(&agent.id, agent.conversation.last_seq, 4)
        .await
        .unwrap();
    assert!(matches!(logs.as_slice(), [preparation, delivery]
    if matches!(&preparation.kind, AgentLogKind::InitialPreparationFailed { failure, .. }
        if failure.class == "agent_lineage_invalid")
    && matches!(&delivery.kind, AgentLogKind::FirstMessageChanged {
        state: FirstMessageDelivery::Failed, recovery_generation: 0,
    })));
    let events = reopened.sandbox_events(&sandbox.id, 0, 16).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
        SandboxEventKind::AgentStatusChanged { agent_id, from: AgentStatus::Starting,
            to: AgentStatus::Failed } if *agent_id == agent.id))
            .count(),
        1
    );
    seed.client.database(&seed.database).drop().await.unwrap();
}
