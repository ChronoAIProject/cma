use super::*;

/// The production reconciler: scoped binding pages under dispatch routing.
fn routed(fixture: &FencedNativeFixture, image: &str, registered: bool) -> SandboxReconciler {
    SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(image),
        Arc::new(fixture.policy()),
        "test".into(),
    )
    .with_dispatch_routing(
        fixture.store.sandbox_admission_routing().unwrap().clone(),
        fixture.store.clone(),
        registered,
    )
}

/// Admit one owner turn, so the runtime restart has live work to interrupt.
async fn begin_turn(
    fixture: &FencedNativeFixture,
    parent: &Sandbox,
    ready: &layer2_core::sandbox::Agent,
) -> (layer2_core::sandbox::Agent, u64) {
    use layer2_core::sandbox::store::{
        AgentConversationMutation, AgentConversationStore, SandboxMutationGuard,
    };
    use layer2_core::sandbox::AgentLogKind;

    let at = layer2_core::now_rfc3339();
    let mut agent = ready.clone();
    let expected_last_seq = agent.conversation.last_seq;
    let turn_sequence = expected_last_seq + 1;
    agent
        .transition(AgentStatus::Working, at.clone(), None)
        .unwrap();
    agent.conversation.active_turn = Some(turn_sequence);
    agent.conversation.last_seq += 2;
    fixture
        .store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(parent)),
            expected_agent_revision: ready.revision,
            expected_last_seq,
            runtime_generation: ready.conversation.runtime_generation.unwrap(),
            agent,
            appended_at: at,
            agent_logs: vec![
                AgentLogKind::TurnStarted {
                    model: None,
                    turn_sequence,
                    origin_key: None,
                },
                AgentLogKind::OwnerMessage {
                    content: "Keep working across the runtime restart.".into(),
                },
            ],
        })
        .await
        .unwrap();
    let working = fixture.store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(working.status, AgentStatus::Working);
    assert_eq!(working.conversation.active_turn, Some(turn_sequence));
    (working, turn_sequence)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RestartCase {
    Live,
    Expired,
    ExpiredWithSettledChild,
    DelayedAborts,
    DelayedCommit,
    UnknownCommit,
}

async fn recover_page(reconciler: &SandboxReconciler, db: &mongodb::Database, case: RestartCase) {
    let (times, mut fault) = match case {
        RestartCase::DelayedAborts => (
            2_i32,
            doc! {
                "failCommands": ["insert"], "blockConnection": true, "blockTimeMS": 2_800,
                "errorCode": 112, "errorLabels": ["TransientTransactionError"],
            },
        ),
        RestartCase::DelayedCommit => (
            1_i32,
            doc! {
                "failCommands": ["commitTransaction"], "blockConnection": true, "blockTimeMS": 5_500,
            },
        ),
        RestartCase::UnknownCommit => (
            5_i32,
            doc! {
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "unknown recovery commit",
                },
            },
        ),
        _ => {
            assert!(reconciler.run_startup_binding_fixture().await.unwrap());
            return;
        }
    };
    let count = |reply: &Document| {
        reply
            .get_i64("count")
            .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
    };
    let admin = db.client().database("admin");
    // This fixture has no heartbeat task. Keep the registered member current
    // while the failpoint holds the transaction or its acknowledgement.
    let member = db
        .collection::<Document>("cma_agent_manager_members")
        .update_one(
            doc! {
                "_id": "fixture-member",
                "protocol": i64::from(layer2_core::agent_ownership::PROTOCOL_VERSION),
                "draining": false,
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            },
            vec![doc! {"$set": {"expires_at": {"$add": ["$$NOW", 30_000_i64]}}}],
        )
        .await
        .unwrap();
    assert_eq!(member.modified_count, 1);
    fault.insert("appName", db.name());
    let armed = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": times}, "data": fault,
        })
        .await
        .unwrap();
    let page = reconciler.run_startup_binding_fixture().await;
    let disarmed = admin
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
    assert_eq!(count(&disarmed) - count(&armed), i64::from(times));
    assert!(page.unwrap());
}

/// Recover a new supervisor boot on the existing Pod through a registered binding page.
pub(super) async fn recover_in_place_process_restart(case: RestartCase) {
    use layer2_core::sandbox::store::{AgentLogStore, WorktreeStore};
    use layer2_core::sandbox::AgentLogKind;

    let (mut fixture, active) = active_native().await;
    assert!(active.runtime.as_ref().unwrap().boot_id.is_some());
    let ready = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let (working, turn) = begin_turn(&fixture, &active, &ready).await;
    let active = fixture.stored(&active.id).await;
    let workspace = fixture
        .store
        .get_workspace(&working.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = fixture
        .store
        .get_worktree(&working.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original = fixture.backend().snapshot().await;
    fixture.backend().restart_process().await;
    let before_observation = after_durable_boundary(&active).await;
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::agent_ownership::{Member, OwnershipStore, PROTOCOL_VERSION};

    let db = fixture.database();
    MongoAgentOwnership::open(db.client(), db.name())
        .await
        .unwrap()
        .register(Member {
            instance_id: "fixture-member".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 16,
        })
        .await
        .unwrap();
    let reconciler = routed(&fixture, &runtime_image(), true);
    recover_page(&reconciler, &db, case).await;
    let completed_observation = SystemTime::now();

    let recovering = fixture.stored(&active.id).await;
    assert_eq!(
        recovering.status,
        SandboxStatus::Reviving,
        "replaced runtime process stays Active: the routed binding page scheduled no recovery"
    );
    assert!(recovering.runtime.is_none());
    assert_eq!(
        recovering.retained_runtime_binding(),
        active.runtime.as_ref()
    );
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(
        interruption.cause,
        layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
    );
    assert!(
        (rfc3339_at(before_observation)..=rfc3339_at(completed_observation))
            .contains(&interruption.detected_at)
    );
    let original_claim = fixture.context(&active.id).await;
    assert_eq!(original_claim.lease.op_kind, MajorOpKind::ReviveSandbox);
    let interrupted = fixture.store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(interrupted.status, AgentStatus::Paused);
    assert_eq!(interrupted.conversation.active_turn, None);
    let log = fixture
        .store
        .agent_log(&working.id, working.conversation.last_seq, 50)
        .await
        .unwrap();
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == turn
            ))
            .count(),
        1,
        "{log:?}"
    );

    // A second routed page sees the recorded recovery and schedules nothing new.
    assert!(reconciler.run_startup_binding_fixture().await.unwrap());
    assert_eq!(fixture.stored(&active.id).await, recovering);

    let due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(original_claim.lease.lease_until_ms).unwrap());
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(10)).await;
    }
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    if matches!(
        case,
        RestartCase::Expired | RestartCase::ExpiredWithSettledChild
    ) {
        let phases = fixture.store.sandbox_phases("reviving");
        let elapsed = phases.server_time_ms().await.unwrap() - 1;
        let row = db
            .collection::<Document>("sandboxes")
            .update_one(
                doc! { "_id": active.id.as_str(), "op_lease.op_id": &original_claim.lease.op_id },
                doc! { "$set": { "op_lease.deadline_at_ms": elapsed } },
            )
            .await
            .unwrap();
        assert_eq!(row.modified_count, 1);
        fixture
            .drive(&active.id, SandboxStatus::Paused, &newer)
            .await;
        if case == RestartCase::ExpiredWithSettledChild {
            // Earlier recovery could park the Agent with only its last settled fence.
            let updated = db.collection::<Document>("agents").update_one(
                doc! {"_id": working.id.as_str(), "status": "paused", "op_lease.op_id": &original_claim.lease.op_id},
                doc! {"$set": {"op_lease": {"op_fence": 7_i64}}},
            ).await.unwrap();
            assert_eq!(updated.modified_count, 1);
        }
        assert!(reconciler.run_startup_binding_fixture().await.unwrap());
        let readmitted = fixture.stored(&active.id).await;
        assert_eq!(readmitted.status, SandboxStatus::Reviving,
            "the stopped, unlaunched runtime-loss rollback must regain a Revive without owner input");
        if case == RestartCase::ExpiredWithSettledChild {
            let child = fixture.store.get_agent(&working.id).await.unwrap().unwrap();
            let lease = child
                .operation_lease()
                .expect("readmission owns the parked child");
            assert_eq!(lease.op_fence, 8);
            assert_eq!(lease.op_id, readmitted.in_flight_operation().unwrap().op_id);
        }
        assert_eq!(
            Some(
                readmitted
                    .retained_home_recovery()
                    .unwrap()
                    .source_generation
            ),
            active.runtime.as_ref().unwrap().provision_generation,
            "the readmitted Revive must name the physical predecessor generation"
        );
    }
    fixture.backend().lose_resume.store(true, Ordering::SeqCst);
    if matches!(
        case,
        RestartCase::Live
            | RestartCase::DelayedAborts
            | RestartCase::DelayedCommit
            | RestartCase::UnknownCommit
    ) {
        fixture
            .worker(&newer)
            .run_one(&active.id, SystemTime::now())
            .await
            .unwrap();
    }
    assert!(
        fixture
            .backend()
            .calls
            .snapshot()
            .contains(&"suspend".into()),
        "runtime-loss Revive must suspend the replaced process before Resume"
    );
    let resumed = fixture
        .drive(&active.id, SandboxStatus::Active, &newer)
        .await;
    let before = active.runtime.as_ref().unwrap();
    let after = resumed.runtime.as_ref().unwrap();
    assert_eq!(resumed.id, active.id);
    assert_eq!(after.runtime_id, before.runtime_id);
    assert_eq!(after.runtime_version, before.runtime_version);
    assert!(after.provision_generation > before.provision_generation);
    assert_ne!(after.boot_id, before.boot_id);
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert!(resumed.lifecycle.suspended_runtime.is_none());
    let restored = fixture.store.get_agent(&working.id).await.unwrap().unwrap();
    assert_eq!(restored.id, working.id);
    assert_eq!(restored.status, AgentStatus::Ready);
    assert_eq!(
        restored.conversation.conversation_id,
        working.conversation.conversation_id
    );
    assert_eq!(
        fixture.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert_eq!(
        fixture.store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    let snapshot = fixture.backend().snapshot().await;
    assert_eq!(snapshot.workspaces, original.workspaces);
    assert_eq!(snapshot.worktrees, original.worktrees);
    assert_eq!(snapshot.homes, original.homes);
    let calls = fixture.backend().calls.snapshot();
    for (operation, count) in [("create", 1), ("resume", 1), ("suspend", 1)] {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.as_str() == operation)
                .count(),
            count,
            "{calls:?}"
        );
    }
    let first = |name: &str| calls.iter().position(|call| call == name).unwrap();
    assert!(first("suspend") < first("verify-suspended"));
    assert!(first("verify-suspended") < first("resume"));
    assert!(calls.contains(&"inspect-retained-predecessor".into()));
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    fixture.finish().await;
}
