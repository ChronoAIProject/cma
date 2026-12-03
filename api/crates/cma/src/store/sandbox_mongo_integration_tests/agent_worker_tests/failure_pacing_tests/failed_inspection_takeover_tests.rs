use super::*;
use layer2_core::agent_ownership::{OwnershipError, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::OriginalOpenReceipt, lifecycle::MajorOpKind,
    store::AgentStartupReady,
};

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn failed_inspection_parks_across_owner_takeover() {
    tokio::try_join!(
        Box::pin(observe_takeover(Inspection::Stop, "auth", false)),
        Box::pin(observe_takeover(Inspection::Reconnect, "auth", false)),
        Box::pin(observe_takeover(
            Inspection::Reconnect,
            "confirm_ambiguous",
            false
        )),
        Box::pin(observe_takeover(Inspection::Stop, "auth", true)),
        Box::pin(observe_takeover(Inspection::Stop, "after_close", false)),
    )
    .unwrap();
}

async fn observe_takeover(
    inspection: Inspection,
    refusal: &'static str,
    interrupt_retry: bool,
) -> Result<(), OwnershipError> {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("inspection_takeover_{}", uuid::Uuid::new_v4().simple());
    let standalone = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = ready_conversation_fixture(&standalone, "inspection").await;
    let row = standalone
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let ready = row.get_document("startup_ready_receipt").unwrap();
    let proof: AgentStartupReady =
        mongodb::bson::deserialize_from_document(ready.get_document("proof").unwrap().clone())
            .unwrap();
    assert_eq!(proof.agent_id, agent.id);
    assert_eq!(
        agent.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    assert_eq!(
        agent.conversation.runtime_generation,
        Some(proof.runtime_generation)
    );
    let expected_open = OriginalOpenReceipt::from_startup(
        ready.get_str("operation_id").unwrap().to_owned(),
        u64::try_from(ready.get_i64("originating_fence").unwrap()).unwrap(),
        &proof,
        agent.ready_at.clone().unwrap(),
    )
    .expect("numbered Ready publication must identify the original Open");
    assert_eq!(agent.work.original_open.as_ref(), Some(&expected_open));
    let workspace = standalone
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut worktree = standalone
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let revision = worktree.revision;
    worktree.path = format!("{}/.worktrees/{}", workspace.path, worktree.name);
    worktree.base_commit = workspace.resolved_commit.unwrap();
    worktree.revision += 1;
    standalone
        .save_worktree(revision, worktree.clone())
        .await
        .unwrap();
    let home = bind_runtime(&standalone, &agent, HANDLE).await;
    let crash_after_close = refusal == "after_close";
    let runtime = Runtime::start(if crash_after_close { "auth" } else { refusal }).await;
    let confirmations = usize::from(refusal == "confirm_ambiguous");
    if inspection == Inspection::Stop {
        standalone
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&agent),
                reason: AgentStopReason::Owner,
                requested_at: layer2_core::rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap();
    }

    let first = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .enable_agent_ownership("first".into())
            .await
            .unwrap()
            .with_agent_inspection_parking(true),
    );
    let owners = first.agent_ownership.as_ref().unwrap();
    let first_manager = OwnershipCoordinator::register(owners.clone(), member("first")).await?;
    let worker = build_worker(
        first.clone(),
        first_manager.clone(),
        runtime.transport.clone(),
        home.clone(),
    );
    let before = first.get_agent(&agent.id).await.unwrap().unwrap();
    let admitted = stored_operation(&first, &agent.id).await;
    match inspection {
        Inspection::Stop => {
            assert_eq!(before.status, AgentStatus::Stopping);
            assert_eq!(admitted.as_ref().unwrap().op_kind, MajorOpKind::StopAgent);
        }
        Inspection::Reconnect => {
            assert_eq!(before.status, AgentStatus::Ready);
            assert!(admitted.is_none());
        }
    }
    assert!(!run_inspection(inspection, &worker, &first, &before, "first").await);
    runtime.assert_counts_with_confirmation(1, confirmations);
    let authority = first_manager.owned().await.pop().unwrap();
    assert!(authority.receiver_cancelled());
    assert!(authority.revoke_transports().await.is_err());
    let original = owners.owner(&agent.id).await?.unwrap();
    assert_eq!(original.token, authority.token);

    let parked = first.get_agent(&agent.id).await.unwrap().unwrap();
    let parked_lease = stored_operation(&first, &agent.id).await;
    if let Some(admitted) = &admitted {
        let held = parked_lease.as_ref().unwrap();
        assert_eq!(held.op_id, admitted.op_id);
        assert_eq!(
            held.effect_keys(agent.id.as_str()),
            admitted.effect_keys(agent.id.as_str())
        );
        assert!(held.op_fence >= admitted.op_fence);
        assert_eq!(held.owner_member, original.token.instance_id);
    } else {
        assert!(parked_lease.is_none());
    }
    assert_eq!(parked.work.attempts, before.work.attempts);
    assert_eq!(parked.work.receipts, before.work.receipts);
    assert_eq!(parked.work.original_open.as_ref(), Some(&expected_open));
    assert_eq!(parked.conversation, before.conversation);
    assert_eq!(parked.status, before.status);
    let field = crate::store::agent_inspection_park::FIELD;
    let row = first
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let marker = row.get_document(field).unwrap();
    if confirmations == 0 {
        assert_eq!(marker.get_str("phase").unwrap(), "challenge");
        assert_eq!(marker.get_str("reason").unwrap(), "http_auth_refused");
        assert_eq!(marker.get_i32("http_status").unwrap(), 403);
    } else {
        assert_eq!(marker.get_str("phase").unwrap(), "confirm");
    }
    let park_id = marker.get_str("id").unwrap();
    owners.heartbeat("first", true).await?;
    tokio::time::timeout(Duration::from_secs(18), async {
        while owners.owner(&agent.id).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the failed receiver never acknowledged release");

    let second = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .enable_agent_ownership("second".into())
            .await
            .unwrap()
            .with_agent_inspection_parking(true),
    );
    let second_manager = OwnershipCoordinator::register(
        second.agent_ownership.as_ref().unwrap().clone(),
        member("second"),
    )
    .await?;
    let worker = build_worker(
        second.clone(),
        second_manager.clone(),
        runtime.transport.clone(),
        home.clone(),
    );
    let healthy = ready_conversation_fixture(&standalone, "healthy").await;
    // An idle Ready Agent has no scheduled work. Admit a non-parked Stop
    // so the discovery page still has a positive control.
    standalone
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&healthy),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap();
    for _ in 0..3 {
        let due = second
            .due_agent_work(&layer2_core::rfc3339_at(SystemTime::now()), 10)
            .await
            .unwrap();
        assert!(due.contains(&healthy.id));
        assert!(!due.contains(&agent.id));
        assert!(!run_inspection(inspection, &worker, &second, &agent, "second").await);
    }
    runtime.assert_counts_with_confirmation(1, confirmations);
    assert!(second_manager.owned().await.is_empty());
    let raw_owner = client
        .database(&name)
        .collection::<mongodb::bson::Document>("cma_agent_manager_owners");
    let current = raw_owner
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        current.get_i64("epoch").unwrap(),
        original.token.epoch as i64
    );
    assert_eq!(second.get_agent(&agent.id).await.unwrap().unwrap(), parked);

    if interrupt_retry {
        use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
        use layer2_core::sandbox::lifecycle::MajorOpKind;
        let second_authority = second_manager.acquire(&agent.id).await?.unwrap();
        let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let buckets = [shard];
        let scope = WorkScope {
            member_instance_id: &second_authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id: shard,
            placement_revision: scope.placement_revision,
        };
        assert!(
            second_authority
                .run(second.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
                .await?
                .unwrap()
                .is_none(),
            "claim transaction itself refuses the parked Stop operation"
        );
        assert!(crate::store::agent_inspection_park::recovery::consume(
            &second.agents,
            agent.id.as_str(),
            park_id
        )
        .await
        .unwrap());
        let (claimed, parent, _, _, lease, status, _) = second_authority
            .run(second.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
            .await?
            .unwrap()
            .unwrap();
        assert_eq!(status, AgentStatus::Stopping);
        assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
        assert_eq!(lease.owner_member, second_authority.token.instance_id);
        let binding = parent.runtime.as_ref().unwrap();
        let mut changed_binding = binding.clone();
        changed_binding.boot_id = Some("b".repeat(32));
        assert_eq!(
            second_authority
                .run(second.confirm_agent_inspection(&claimed, &lease, &changed_binding))
                .await
                .unwrap(),
            Err(SandboxStoreError::Conflict)
        );
        let removed = second
            .agents
            .find_one_and_update(
                doc! {"_id": agent.id.as_str()},
                doc! {"$unset": {field: ""}},
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            second_authority
                .run(second.confirm_agent_inspection(&claimed, &lease, binding))
                .await
                .unwrap(),
            Err(SandboxStoreError::Conflict)
        );
        second
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {field: removed.get_document(field).unwrap().clone()}},
            )
            .await
            .unwrap();

        assert!(second.agent_inspection_parked(&agent.id).await.unwrap());
        assert!(!crate::store::agent_inspection_park::recovery::consume(
            &second.agents,
            agent.id.as_str(),
            park_id
        )
        .await
        .unwrap());
        let second_owners = second.agent_ownership.as_ref().unwrap();
        second_owners.heartbeat("second", true).await?;
        tokio::time::timeout(Duration::from_secs(18), async {
            while second_owners.owner(&agent.id).await.unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the interrupted worker did not release its ownership");
        let replacement = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership("first-restarted".into())
                .await
                .unwrap()
                .with_agent_inspection_parking(true),
        );
        let replacement_manager = OwnershipCoordinator::register(
            replacement.agent_ownership.as_ref().unwrap().clone(),
            member("first-restarted"),
        )
        .await?;
        assert!(replacement
            .agent_inspection_parked(&agent.id)
            .await
            .unwrap());
        assert!(!replacement
            .due_agent_work(&layer2_core::rfc3339_at(SystemTime::now()), 10)
            .await
            .unwrap()
            .contains(&agent.id));
        assert!(replacement_manager.owned().await.is_empty());
        let owner = raw_owner
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            owner.get_i64("epoch").unwrap(),
            second_authority.token.epoch as i64
        );
        runtime.assert_counts(1);
        client.database(&name).drop().await.unwrap();
        return Ok(());
    }

    use crate::store::agent_inspection_park::recovery::consume;
    assert!(
        !consume(&second.agents, agent.id.as_str(), "expired-review")
            .await
            .unwrap()
    );
    assert!(consume(&second.agents, agent.id.as_str(), park_id)
        .await
        .unwrap());
    assert!(!consume(&second.agents, agent.id.as_str(), park_id)
        .await
        .unwrap());
    if crash_after_close {
        runtime.repair();
        runtime.hold_first_close();
        let target = agent.id.clone();
        let task = tokio::spawn(async move { worker.run_one(&target, SystemTime::now()).await });
        tokio::time::timeout(Duration::from_secs(8), runtime.close_received())
            .await
            .unwrap();
        assert!(!second.agent_inspection_parked(&agent.id).await.unwrap());
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        runtime.release_close();
        let second_owners = second.agent_ownership.as_ref().unwrap();
        second_owners.heartbeat("second", true).await?;
        tokio::time::timeout(Duration::from_secs(18), async {
            while second_owners.owner(&agent.id).await.unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the interrupted Close retains the original lease until expiry");
        let successor = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership("first-restarted".into())
                .await
                .unwrap()
                .with_agent_inspection_parking(true),
        );
        let manager = OwnershipCoordinator::register(
            successor.agent_ownership.as_ref().unwrap().clone(),
            member("first-restarted"),
        )
        .await?;
        let worker = build_worker(successor.clone(), manager, runtime.transport.clone(), home);
        assert!(run_inspection(inspection, &worker, &successor, &agent, "first-restarted").await);
        assert_stop_finality(&successor, &agent.id, admitted.as_ref().unwrap()).await;
        runtime.assert_close_replayed();
        client.database(&name).drop().await.unwrap();
        return Ok(());
    }
    if confirmations == 0 {
        runtime.repair();
        assert!(run_inspection(inspection, &worker, &second, &agent, "second").await);
        let advanced = second.get_agent(&agent.id).await.unwrap().unwrap();
        let controls = if inspection == Inspection::Stop {
            assert_stop_finality(&second, &agent.id, admitted.as_ref().unwrap()).await;
            3
        } else {
            assert_eq!(advanced.status, parked.status);
            assert!(stored_operation(&second, &agent.id).await.is_none());
            assert_eq!(advanced.conversation, parked.conversation);
            let completion = second
                .agent_log(&agent.id, parked.conversation.last_seq, 2)
                .await
                .unwrap();
            assert!(completion.is_empty());
            2
        };
        runtime.assert_repaired_probe(controls);
        assert!(!second.agent_inspection_parked(&agent.id).await.unwrap());
    } else {
        assert!(!run_inspection(inspection, &worker, &second, &agent, "second").await);
        runtime.assert_counts_with_confirmation(2, 2 * confirmations);
        let next = second
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let next = next.get_document(field).unwrap();
        assert_ne!(next.get_str("id").unwrap(), park_id);
        assert!(next.get_bool("probe_spent").unwrap());
    }
    let next = second
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        next.get_i64("agent_manager_work_epoch").unwrap(),
        original.token.epoch as i64 + 1
    );
    println!(
        "inspection={inspection:?} unchanged_epoch={} deferred_attempts=3 reviewed_retry=1",
        original.token.epoch
    );

    client.database(&name).drop().await.unwrap();
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inspection {
    Stop,
    Reconnect,
}

async fn run_inspection(
    inspection: Inspection,
    worker: &Arc<AgentWorker>,
    store: &Arc<MongoSandboxStore>,
    agent: &Agent,
    member: &str,
) -> bool {
    match inspection {
        Inspection::Stop => worker.run_one(&agent.id, SystemTime::now()).await.unwrap(),
        Inspection::Reconnect => {
            let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
            let scope = WorkScope {
                member_instance_id: member,
                protocol: PROTOCOL_VERSION,
                buckets: &buckets,
                placement_revision: 1,
            };
            worker
                .scoped_connections(store.clone())
                .reconcile_in(&scope, SystemTime::now())
                .await
                .unwrap()
                > 0
        }
    }
}
