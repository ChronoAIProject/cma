use super::retiring_runtime_capture::{assert_sidecars_present, seed_dispatched_teardown};
use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, DurableLiveAgentStopper,
    EmptyAgentSkillResolver,
};
use crate::sandbox::worker::LiveAgentStopper;
use crate::sandbox::LiveAgentRegistry;
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD, restart_cancel::TEARDOWN, restart_dispatch::DISPATCH_FIELD,
        restart_teardown::FINISHED,
    },
    sandbox_mongo_integration_tests::native_home_fixture::native_home,
};
use layer2_core::sandbox::store::{
    AgentRestartTeardownProof, AgentRestartTeardownPublication, AgentWorkPublicationLineage,
    AgentWorkPublicationParents, SandboxTransaction, SandboxTransactionStore,
};
use layer2_core::sandbox::AgentOperationService;
use layer2_core::{rfc3339_at, seconds_from_rfc3339};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
    RuntimeProvisionRequest, SandboxAdapter,
};
use std::sync::atomic::{AtomicBool, Ordering};

struct ToggleNativeHomes {
    absent: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl HomeVolumeStore for ToggleNativeHomes {
    async fn confirm_allocation_absent(
        &self,
        home: &HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        if !home.request.policy.is_native_vct() || home.receipt.native_authority.is_none() {
            return Err(AdapterError::Rejected("native home required".into()));
        }
        if self.absent.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(AdapterError::Unavailable("allocation still present".into()))
        }
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(Vec::new())
    }

    async fn prepare(
        &self,
        _request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        Err(AdapterError::Unsupported("fixture".into()))
    }

    async fn verify(&self, _attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        Ok(())
    }

    async fn remove(
        &self,
        _request: &HomeVolumeRequest,
        _receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn already_stripped_and_paused_native_parent_settles_restart_teardown_on_resume() {
    for segmented in [false, true] {
        for from_paused in [false, true] {
            exercise_missing_native(segmented, from_paused).await;
        }
    }
}

async fn exercise_missing_native(segmented: bool, from_paused: bool) {
    let (client, name) = database("retire_missing_native_restart").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.missing_runtime_stop_enabled = true;
    let store = Arc::new(store);
    let (mut stopped, mut source) = stopped_agent(&store).await;
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let workspace_for_lineage = store
        .get_workspace(&stopped.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut worktree_for_lineage = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    worktree_for_lineage.path = format!(
        "{}/.worktrees/{}",
        workspace_for_lineage.path, worktree_for_lineage.name
    );
    worktree_for_lineage.base_commit = workspace_for_lineage.resolved_commit.clone().unwrap();
    replace_worktree_fixture(&store, &worktree_for_lineage).await;
    let mut parent = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = parent.revision;
    let home = native_home(&parent.id);
    let home_identity = home.attachment().unwrap().identity().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:native:original-uid".into();
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    source.runtime.runtime.home_identity = home_identity.clone();
    store.save_sandbox(expected, parent.clone()).await.unwrap();

    let now = SystemTime::now();
    let (mut retiring, scheduled, restart, accepted, dispatch) =
        seed_dispatched_teardown(&store, &stopped, &source, now).await;
    let original_binding = retiring.runtime.clone().unwrap();

    let absent = Arc::new(AtomicBool::new(false));
    let (base_adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = Arc::new(base_adapter.with_home_volumes(Arc::new(ToggleNativeHomes {
        absent: absent.clone(),
    })));
    let registry = Arc::new(LiveAgentRegistry::default());
    let mut config = AgentWorkerConfig::new("teardown-worker", "test");
    config.native_retirement_finality_enabled = true;
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
        },
        config,
    );

    if from_paused {
        // A Paused (unretired) parent or a Retiring parent with suspended_runtime
        // still attached must never settle before teardown clears the binding.
        let mut paused = retiring.clone();
        paused.status = SandboxStatus::Paused;
        paused.runtime = None;
        paused.lifecycle.suspended_runtime = Some(Box::new(original_binding));
        paused.lifecycle.home_recovery =
            Some(Box::new(layer2_core::sandbox::SandboxHomeRecovery {
                home_identity,
                source_generation: 1,
                resume_pause: None,
            }));
        paused.work.step = SandboxWorkStep::None;
        paused.revision += 1;
        store
            .sandboxes
            .update_one(
                doc! {"_id": paused.id.as_str()},
                doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&paused).unwrap()},
            )
            .await
            .unwrap();
        absent.store(true, Ordering::SeqCst);
        assert!(worker.run_one(&scheduled.id, now).await.unwrap());
        let still_starting = store.get_agent(&scheduled.id).await.unwrap().unwrap();
        assert_eq!(
            (still_starting.status, still_starting.work.step),
            (AgentStatus::Starting, AgentWorkStep::RestartTeardown)
        );
        // Transition Paused -> Retiring while suspended_runtime is still present.
        let mut retiring_suspended = paused.clone();
        retiring_suspended
            .begin_retirement(rfc3339_at(now))
            .unwrap();
        store
            .save_sandbox(paused.revision, retiring_suspended.clone())
            .await
            .unwrap();
        // The Paused attempt includes elapsed work when scheduling its retry.
        let retry_at = SystemTime::UNIX_EPOCH
            + Duration::from_secs(
                seconds_from_rfc3339(&still_starting.work.ready_at).expect("persisted retry time"),
            );
        assert!(worker.run_one(&scheduled.id, retry_at).await.unwrap());
        assert_eq!(
            store
                .get_agent(&scheduled.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            AgentStatus::Starting
        );
        retiring = retiring_suspended;
        let rev = retiring.revision;
        retiring.lifecycle.suspended_runtime = None;
        retiring.revision += 1;
        store.save_sandbox(rev, retiring.clone()).await.unwrap();
        absent.store(false, Ordering::SeqCst);
    } else {
        let rev = retiring.revision;
        retiring.runtime = None;
        retiring.revision += 1;
        store.save_sandbox(rev, retiring.clone()).await.unwrap();
    }

    // 1) Refusal when provider allocation absence is unproved.
    assert!(worker
        .run_one(&scheduled.id, now + Duration::from_secs(90))
        .await
        .unwrap());
    let pending = store.get_agent(&scheduled.id).await.unwrap().unwrap();
    assert_eq!(
        (pending.status, pending.work.step),
        (AgentStatus::Starting, AgentWorkStep::RestartTeardown)
    );
    assert_sidecars_present(&store, &scheduled.id).await;

    // 2) Refusal when a replacement runtime for this Sandbox appears in inventory.
    absent.store(true, Ordering::SeqCst);
    let spec = crate::sandbox::sandbox_spec(&retiring, "test").unwrap();
    let replacement = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(2, spec))
        .await
        .unwrap();
    assert!(worker
        .run_one(&scheduled.id, now + Duration::from_secs(240))
        .await
        .unwrap());
    assert_eq!(
        store
            .get_agent(&scheduled.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Starting
    );
    assert_sidecars_present(&store, &scheduled.id).await;
    adapter.teardown(&replacement).await.unwrap();

    // 3) Exhaust parent and park child with an active stale lease; flag-off must
    // refuse, and resume must atomically wake Starting/RestartTeardown.
    let stale_claim = store
        .claim_agent_work(
            &scheduled.id,
            "stale-teardown-worker",
            rfc3339_at(now + Duration::from_secs(600)),
            rfc3339_at(now + Duration::from_secs(900)),
        )
        .await
        .unwrap()
        .unwrap();
    let stale_teardown = store.agent_restart_teardown(&stale_claim).await.unwrap();
    let workspace = store
        .get_workspace(&stopped.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();

    let flag_off = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        flag_off
            .publish_agent_restart_teardown(AgentRestartTeardownPublication {
                claimed: stale_claim.clone(),
                teardown: stale_teardown.clone(),
                proof: AgentRestartTeardownProof::MissingNativeRuntime,
                parents: AgentWorkPublicationParents {
                    sandbox_revision: retiring.revision,
                    workspace_revision: workspace.revision,
                    worktree_revision: worktree.revision,
                    lineage: AgentWorkPublicationLineage::Authorized,
                },
                published_at: rfc3339_at(now + Duration::from_secs(601)),
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );

    let rev = retiring.revision;
    retiring.work.ready_at = "9999-12-31T23:59:59Z".into();
    retiring.work.attempts = 13;
    retiring.revision += 1;
    store.save_sandbox(rev, retiring.clone()).await.unwrap();

    let resume_at = rfc3339_at(now + Duration::from_secs(605));
    let mut resumed = retiring.clone();
    resumed
        .work
        .schedule(SandboxWorkStep::StopAgents, resume_at.clone());
    resumed.revision += 1;
    resumed.updated_at.clone_from(&resume_at);
    store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: retiring.revision,
            sandbox: Box::new(resumed.clone()),
            event_at: resume_at.clone(),
            event: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Retiring,
                to: SandboxStatus::Retiring,
            },
        })
        .await
        .unwrap();

    let woken = store.get_agent(&scheduled.id).await.unwrap().unwrap();
    assert_eq!(woken.revision, stale_claim.revision + 1);
    assert!(woken.work.lease.is_none());
    assert_eq!(woken.work.ready_at, resume_at);

    let stale_pub = AgentRestartTeardownPublication {
        claimed: stale_claim,
        teardown: stale_teardown,
        proof: AgentRestartTeardownProof::MissingNativeRuntime,
        parents: AgentWorkPublicationParents {
            sandbox_revision: resumed.revision,
            workspace_revision: workspace.revision,
            worktree_revision: worktree.revision,
            lineage: AgentWorkPublicationLineage::Authorized,
        },
        published_at: resume_at,
    };
    assert_eq!(
        store.publish_agent_restart_teardown(stale_pub).await,
        Err(SandboxStoreError::Conflict)
    );

    // 4) Run AgentWorker::restart_teardown with proved absence -> settles cleanly.
    assert!(worker
        .run_one(&scheduled.id, now + Duration::from_secs(606))
        .await
        .unwrap());

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let settled = reopened.get_agent(&scheduled.id).await.unwrap().unwrap();
    assert_eq!(settled.status, AgentStatus::Stopped);
    assert_eq!(settled.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert_eq!(settled.work.step, AgentWorkStep::None);
    assert!(settled.work.cleanup_debt.is_empty());
    assert!(settled.work.receipts.is_empty());

    let row = reopened
        .agents
        .find_one(doc! {"_id": settled.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let finished = row
        .get_document(FINISHED)
        .expect("FINISHED receipt must be recorded transactionally");
    assert_eq!(
        finished
            .get_document("proof")
            .unwrap()
            .get_str("kind")
            .unwrap(),
        "missing_native_runtime"
    );
    assert_eq!(
        finished.get_i64("revision").unwrap(),
        i64::try_from(settled.revision).unwrap()
    );
    for key in [
        ACTIVE_RESTART_FIELD,
        DISPATCH_FIELD,
        TEARDOWN,
        RESTART_PREDECESSOR_FIELD,
    ] {
        assert!(!row.contains_key(key), "sidecar {key} must be cleared");
    }
    assert!(read_control_receipts(&row, &settled).is_ok());
    assert!(!reopened.has_owner_stop_receipt(&settled).await.unwrap());

    // Idempotency across worker restart & store reopen.
    assert!(!worker
        .run_one(&scheduled.id, now + Duration::from_secs(607))
        .await
        .unwrap());
    assert_eq!(
        reopened.prepare_agent_restart_dispatch(dispatch).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        reopened.schedule_agent_restart(restart).await.unwrap(),
        accepted
    );
    let stop_gate = DurableLiveAgentStopper::new(store.clone(), registry)
        .stop_live_agents(&resumed, None, "retirement-stop-complete")
        .await;
    assert!(stop_gate.is_ok(), "{stop_gate:?}");
    client.database(&name).drop().await.unwrap();
}
