use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5_delete_active_and_paused_unbind_once() {
    use super::boundaries::{
        assert_active_delete_finality, assert_delete_route_debt, assert_paused_tombstones,
        reject_wrong_delete_authority, seed_delete_route, seed_paused_delete_parent,
    };
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::store::AgentStopRequest;
    use mongodb::bson::Document;

    for paused in [false, true] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let agent = harness.admit("delete-target", Vec::new()).await;
        let sibling = harness.admit("delete-sibling", Vec::new()).await;
        for id in [&agent.id, &sibling.id] {
            assert_eq!(
                fixture.run(&fixture.candidate(id).await).await,
                ScheduleOutcome::Completed
            );
            assert_eq!(harness.stored(id).await.status, AgentStatus::Ready);
        }
        let ready = harness.stored(&agent.id).await;
        let sibling = harness.stored(&sibling.id).await;
        seed_delete_route(&fixture, &ready, "target").await;
        seed_delete_route(&fixture, &sibling, "sibling").await;
        let home = if paused {
            Some(seed_paused_delete_parent(&fixture, &ready).await)
        } else {
            harness
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap();
            assert_eq!(
                fixture.run(&fixture.candidate(&agent.id).await).await,
                ScheduleOutcome::Completed
            );
            assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Stopped);
            None
        };
        let current = harness.stored(&agent.id).await;
        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&current),
            requested_at: layer2_core::now_rfc3339(),
        };
        let requests_before = harness.backend.requests().await.len();
        let accepted = harness
            .store
            .schedule_agent_delete(request.clone())
            .await
            .unwrap();
        let debts = fixture.database.collection::<Document>("outbox_debts");
        let filter = doc! {"kind": "channel_unbind", "resource_kind": "agent"};
        let debt = debts.find_one(filter.clone()).await.unwrap().unwrap();
        assert_delete_route_debt(harness.store.as_ref(), &agent, &debt).await;
        if let Some(home) = home {
            assert_eq!(accepted.agent().status, AgentStatus::Deleted);
            assert_eq!(harness.backend.requests().await.len(), requests_before);
            assert_paused_tombstones(&fixture, &agent, &home).await;
        } else {
            assert_eq!(
                fixture.lease(&agent.id).await.op_kind,
                MajorOpKind::DeleteAgent
            );
            reject_wrong_delete_authority(&fixture, accepted.agent()).await;
            assert_eq!(
                fixture.run(&fixture.candidate(&agent.id).await).await,
                ScheduleOutcome::Completed
            );
            assert_active_delete_finality(&fixture, &agent, &sibling).await;
        }
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(
            deleted.conversation.conversation_id,
            ready.conversation.conversation_id
        );
        assert_eq!(
            harness
                .store
                .get_worktree(&agent.worktree_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorktreeStatus::Removed
        );
        assert_eq!(harness.stored(&sibling.id).await, sibling);
        assert_eq!(
            harness
                .store
                .schedule_agent_delete(request)
                .await
                .unwrap()
                .agent(),
            &deleted
        );
        assert_eq!(debts.count_documents(filter.clone()).await.unwrap(), 1);
        assert_eq!(debts.find_one(filter).await.unwrap(), Some(debt));
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5b_delete_during_starting_fences_late_open() {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use mongodb::bson::Document;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = fixture.admit_with_funded_prompt("delete-during-open").await;
    let startup_lease = fixture.lease(&agent.id).await;
    let open_key = startup_lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (opened, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, open_key.as_str());
    let candidate = fixture.candidate(&agent.id).await;
    let opening = fixture.run(&candidate);
    tokio::pin!(opening);
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": agent.id.as_str()};
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            result = opened => result.expect("the receiver must open the slot before replying"),
            result = &mut opening => panic!("startup finished before the reply was held: {result:?}"),
        };
        let starting = harness.stored(&agent.id).await;
        assert_eq!(starting.status, AgentStatus::Starting);
        assert!(starting.conversation.conversation_id.is_none());
        assert_eq!(
            commands.find_one(command_filter.clone()).await.unwrap().unwrap().get_str("status").ok(),
            Some("pending_startup"),
        );
        assert_eq!(harness.backend.snapshot(&harness.runtime).await.unwrap().agents.len(), 1);

        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&starting),
            requested_at: layer2_core::now_rfc3339(),
        };
        let accepted = harness.store.schedule_agent_delete(request.clone()).await.unwrap();
        let delete_lease = fixture.lease(&agent.id).await;
        assert_eq!(delete_lease.op_kind, MajorOpKind::DeleteAgent);
        assert!(delete_lease.op_fence > startup_lease.op_fence);
        let interrupted = commands.find_one(command_filter.clone()).await.unwrap().unwrap();
        assert_eq!(interrupted.get_str("status").ok(), Some("interrupted"));
        let cutoff = interrupted.get_document("interruption").unwrap();
        assert_eq!(cutoff.get_str("op_id").ok(), Some(delete_lease.op_id.as_str()));
        assert_eq!(cutoff.get_i64("op_fence").ok(), Some(i64::try_from(delete_lease.op_fence).unwrap()));
        assert_eq!(cutoff.get_i64("event_cursor").ok(), Some(i64::try_from(accepted.agent().conversation.last_seq).unwrap()));
        let delete_candidate = fixture.candidate(&agent.id).await;
        assert_eq!(fixture.run(&delete_candidate).await, ScheduleOutcome::Completed);
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(fixture.row(&agent.id).await.contains_key("agent_delete_finality"));

        release.send(()).expect("the opened reply must still be held");
        assert_eq!(opening.await, ScheduleOutcome::Idle);
        assert_eq!(harness.stored(&agent.id).await, deleted);
        assert!(deleted.conversation.conversation_id.is_none());
        assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert_eq!(
            harness.store.get_worktree(&agent.worktree_id).await.unwrap().unwrap().status,
            WorktreeStatus::Removed,
        );
        let replay = harness.store.schedule_agent_delete(request).await.unwrap();
        assert_eq!(replay.agent(), &deleted);
        assert_eq!(commands.count_documents(command_filter.clone()).await.unwrap(), 1);
        assert_eq!(commands.find_one(command_filter).await.unwrap(), Some(interrupted));
    })
    .await
    .expect("Delete must settle while the Open reply is held");
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5_delete_active_and_paused_unbind_once() {
    use super::boundaries::{
        assert_active_delete_finality, assert_delete_route_debt, assert_paused_tombstones,
        reject_wrong_delete_authority, seed_delete_route, seed_paused_delete_parent,
    };
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::store::AgentStopRequest;
    use mongodb::bson::Document;

    for paused in [false, true] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let agent = harness.admit("delete-target", Vec::new()).await;
        let sibling = harness.admit("delete-sibling", Vec::new()).await;
        for id in [&agent.id, &sibling.id] {
            assert_eq!(
                fixture.run(&fixture.candidate(id).await).await,
                ScheduleOutcome::Completed
            );
            assert_eq!(harness.stored(id).await.status, AgentStatus::Ready);
        }
        let ready = harness.stored(&agent.id).await;
        let sibling = harness.stored(&sibling.id).await;
        seed_delete_route(&fixture, &ready, "target").await;
        seed_delete_route(&fixture, &sibling, "sibling").await;
        let home = if paused {
            Some(seed_paused_delete_parent(&fixture, &ready).await)
        } else {
            harness
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap();
            assert_eq!(
                fixture.run(&fixture.candidate(&agent.id).await).await,
                ScheduleOutcome::Completed
            );
            assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Stopped);
            None
        };
        let current = harness.stored(&agent.id).await;
        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&current),
            requested_at: layer2_core::now_rfc3339(),
        };
        let requests_before = harness.backend.requests().await.len();
        let accepted = harness
            .store
            .schedule_agent_delete(request.clone())
            .await
            .unwrap();
        let debts = fixture.database.collection::<Document>("outbox_debts");
        let filter = doc! {"kind": "channel_unbind", "resource_kind": "agent"};
        let debt = debts.find_one(filter.clone()).await.unwrap().unwrap();
        assert_delete_route_debt(harness.store.as_ref(), &agent, &debt).await;
        if let Some(home) = home {
            assert_eq!(accepted.agent().status, AgentStatus::Deleted);
            assert_eq!(harness.backend.requests().await.len(), requests_before);
            assert_paused_tombstones(&fixture, &agent, &home).await;
        } else {
            assert_eq!(accepted.agent().status, AgentStatus::Deleting);
            reject_wrong_delete_authority(&fixture, accepted.agent()).await;
            assert_eq!(
                fixture.run(&fixture.candidate(&agent.id).await).await,
                ScheduleOutcome::Completed
            );
            assert_active_delete_finality(&fixture, &agent, &sibling).await;
        }
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(
            deleted.conversation.conversation_id,
            ready.conversation.conversation_id
        );
        assert_eq!(
            harness
                .store
                .get_worktree(&agent.worktree_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorktreeStatus::Removed
        );
        assert_eq!(harness.stored(&sibling.id).await, sibling);
        assert_eq!(
            harness
                .store
                .schedule_agent_delete(request)
                .await
                .unwrap()
                .agent(),
            &deleted
        );
        assert_eq!(debts.count_documents(filter.clone()).await.unwrap(), 1);
        assert_eq!(debts.find_one(filter).await.unwrap(), Some(debt));
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c5b_delete_during_starting_fences_late_open() {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
    use mongodb::bson::Document;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    configure_funding(&fixture.database, &harness.workspace.owner).await;
    let agent = harness
        .admit_with_first_message("delete-during-open", Vec::new(), Some("first prompt"))
        .await;
    let startup_lease = fixture.lease(&agent.id).await;
    let open_key = startup_lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (opened, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, open_key.as_str());
    let candidate = fixture.candidate(&agent.id).await;
    let opening = fixture.run(&candidate);
    tokio::pin!(opening);
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": agent.id.as_str()};
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            result = opened => result.expect("the receiver must open the slot before replying"),
            result = &mut opening => panic!("startup finished before the reply was held: {result:?}"),
        };
        let starting = harness.stored(&agent.id).await;
        assert_eq!(starting.status, AgentStatus::Starting);
        assert!(starting.conversation.conversation_id.is_none());
        assert_eq!(
            commands.find_one(command_filter.clone()).await.unwrap().unwrap().get_str("status").ok(),
            Some("pending_startup"),
        );
        assert_eq!(harness.backend.snapshot(&harness.runtime).await.unwrap().agents.len(), 1);

        let request = AgentDeleteRequest {
            target: AgentControlTarget::from(&starting),
            requested_at: layer2_core::now_rfc3339(),
        };
        let accepted = harness.store.schedule_agent_delete(request.clone()).await.unwrap();
        assert_eq!(accepted.agent().status, AgentStatus::Deleting);
        let delete_lease = fixture.lease(&agent.id).await;
        assert!(delete_lease.op_fence > startup_lease.op_fence);
        let interrupted = commands.find_one(command_filter.clone()).await.unwrap().unwrap();
        assert_eq!(interrupted.get_str("status").ok(), Some("interrupted"));
        let cutoff = interrupted.get_document("interruption").unwrap();
        assert_eq!(cutoff.get_str("op_id").ok(), Some(delete_lease.op_id.as_str()));
        assert_eq!(cutoff.get_i64("op_fence").ok(), Some(i64::try_from(delete_lease.op_fence).unwrap()));
        assert_eq!(cutoff.get_i64("event_cursor").ok(), Some(i64::try_from(accepted.agent().conversation.last_seq).unwrap()));
        let delete_candidate = fixture.candidate(&agent.id).await;
        assert_eq!(fixture.run(&delete_candidate).await, ScheduleOutcome::Completed);
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(fixture.row(&agent.id).await.contains_key("agent_delete_finality"));

        release.send(()).expect("the opened reply must still be held");
        assert_eq!(opening.await, ScheduleOutcome::Idle);
        assert_eq!(harness.stored(&agent.id).await, deleted);
        assert!(deleted.conversation.conversation_id.is_none());
        assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(snapshot.agents.is_empty());
        assert!(snapshot.worktrees.is_empty());
        assert_eq!(
            harness.store.get_worktree(&agent.worktree_id).await.unwrap().unwrap().status,
            WorktreeStatus::Removed,
        );
        let replay = harness.store.schedule_agent_delete(request).await.unwrap();
        assert_eq!(replay.agent(), &deleted);
        assert_eq!(commands.count_documents(command_filter.clone()).await.unwrap(), 1);
        assert_eq!(commands.find_one(command_filter).await.unwrap(), Some(interrupted));
    })
    .await
    .expect("Delete must settle while the Open reply is held");
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn direct_durable_admission_matrix() {
    for deleting in [false, true] {
        let f = Fixture::new(deleting).await;
        for ingress in [f.owner, 1 - f.owner] {
            f.request("healthy", ingress, 202, None).await;
        }
        f.complete().await;
        f.close().await;

        let f = Fixture::new(deleting).await;
        TransportAuthority::revoke(f.authority.as_ref());
        let revision = f.h.stored(&f.agent.id).await.revision;
        for ingress in [f.owner, 1 - f.owner] {
            f.request("receiver_cancelled_live_lease", ingress, 202, None)
                .await;
        }
        assert_eq!(f.h.stored(&f.agent.id).await.revision, revision + 1);
        f.assert_pending_while_cancelled("receiver_cancelled_live_lease")
            .await;
        assert!(f.replicas[f.owner]
            .coordinator
            .acquire(&f.agent.id)
            .await
            .unwrap()
            .is_none());
        f.close().await;

        let f = Fixture::new(deleting).await;
        f.authority.revoke();
        for ingress in [f.owner, 1 - f.owner] {
            f.request("ordinary_stale_authority", ingress, 202, None)
                .await;
        }
        f.assert_pending_while_cancelled("ordinary_stale_authority")
            .await;
        f.close().await;

        let f = Fixture::new(deleting).await;
        let (receiver, ack, server) = super::receiver(&f.authority).await;
        TransportAuthority::revoke(f.authority.as_ref());
        for round in 0..3 {
            assert!(f.replicas[f.owner]
                .coordinator
                .handoff(&f.authority, f.authority.revoke_transports())
                .await
                .is_err());
            assert!(f.ownership.owner(&f.agent.id).await.unwrap().is_some());
            for ingress in [f.owner, 1 - f.owner] {
                f.request(&format!("receiver404_round{round}"), ingress, 202, None)
                    .await;
            }
        }
        f.assert_pending_while_cancelled("receiver404_rounds").await;
        ack.store(true, Ordering::SeqCst);
        f.replicas[f.owner]
            .coordinator
            .handoff(&f.authority, f.authority.revoke_transports())
            .await
            .unwrap();
        assert!(f.ownership.owner(&f.agent.id).await.unwrap().is_none());
        for ingress in [1 - f.owner, f.owner] {
            f.request("exact_ack_recovery", ingress, 202, None).await;
        }
        f.acquire_successor_for_worker().await;
        let successor = f.ownership.owner(&f.agent.id).await.unwrap().unwrap();
        assert!(successor.token.epoch > f.authority.token.epoch);
        f.ownership.release(&f.authority.token).await.unwrap();
        assert_eq!(
            f.ownership.owner(&f.agent.id).await.unwrap().unwrap().token,
            successor.token
        );
        println!(
            "AM503_RECOVERY {}",
            json!({"mode":"ack","revocations":receiver.calls.load(Ordering::SeqCst),"successor_epoch":successor.token.epoch,"old_release_preserved_successor":true})
        );
        f.complete().await;
        server.abort();
        f.close().await;

        let f = Fixture::new(deleting).await;
        let (receiver, _, server) = super::receiver(&f.authority).await;
        TransportAuthority::revoke(f.authority.as_ref());
        let start = tokio::time::Instant::now();
        while f.ownership.owner(&f.agent.id).await.unwrap().is_some() {
            assert!(start.elapsed() < Duration::from_secs(22));
            for replica in &f.replicas {
                replica.coordinator.maintain().await.unwrap();
            }
            assert!(f.replicas[f.owner]
                .coordinator
                .handoff(&f.authority, f.authority.revoke_transports())
                .await
                .is_err());
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        for ingress in [1 - f.owner, f.owner] {
            f.request("real_expiry_receiver_still404", ingress, 202, None)
                .await;
        }
        f.acquire_successor_for_worker().await;
        let successor = f.ownership.owner(&f.agent.id).await.unwrap().unwrap();
        assert!(successor.token.epoch > f.authority.token.epoch);
        assert!(f.replicas[f.owner]
            .coordinator
            .forget_cancelled(&f.authority)
            .await
            .unwrap());
        f.ownership.release(&f.authority.token).await.unwrap();
        assert_eq!(
            f.ownership.owner(&f.agent.id).await.unwrap().unwrap().token,
            successor.token
        );
        println!(
            "AM503_RECOVERY {}",
            json!({"mode":"natural_expiry","wait_ms":start.elapsed().as_millis(),"revocations":receiver.calls.load(Ordering::SeqCst),"successor_epoch":successor.token.epoch,"old_release_preserved_successor":true})
        );
        f.complete().await;
        server.abort();
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn durable_control_store_faults() {
    for deleting in [false, true] {
        for peer in [false, true] {
            let f = Fixture::new(deleting).await;
            let ingress = if peer { 1 - f.owner } else { f.owner };
            // Ownership and idempotency use another Mongo client; fail only control writes.
            f.fail_commands(doc!{"failCommands":["update"],"errorCode":112,"errorLabels":["TransientTransactionError"]},"alwaysOn".into()).await;
            f.request(
                "control_transient_retry_exhaustion",
                ingress,
                503,
                Some("instance_service_unavailable"),
            )
            .await;
            f.disable_failpoint().await;
            assert_eq!(f.failed_commands.load(Ordering::SeqCst), 8);
            assert_eq!(f.h.stored(&f.agent.id).await.revision, f.agent.revision);
            f.request("control_store_recovered", ingress, 202, None)
                .await;
            f.complete().await;
            f.close().await;

            let f = Fixture::new(deleting).await;
            f.fail_commands(doc!{"failCommands":["commitTransaction"],"writeConcernError":{"code":50,"codeName":"MaxTimeMSExpired","errmsg":"local injected ambiguous commit"}},doc!{"times":5}.into()).await;
            f.request(
                "committed_unknown_reply_reconciled",
                if peer { 1 - f.owner } else { f.owner },
                202,
                None,
            )
            .await;
            f.disable_failpoint().await;
            let revision = f.h.stored(&f.agent.id).await.revision;
            f.request("unknown_reply_replay", f.owner, 202, None).await;
            assert_eq!(f.h.stored(&f.agent.id).await.revision, revision);
            f.complete().await;
            f.close().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn durable_stop_survives_post_commit_cancellation() {
    for peer in [false, true] {
        let f = Fixture::new(false).await;
        f.cancel_after_fence.store(true, Ordering::SeqCst);
        f.request(
            "stop_committed_then_receiver_cancelled",
            if peer { 1 - f.owner } else { f.owner },
            202,
            None,
        )
        .await;
        let after = f.h.stored(&f.agent.id).await;
        assert_ne!(after.work.step, AgentWorkStep::None);
        assert_eq!(after.requested_stop_reason, Some(AgentStopReason::Owner));
        assert!(after.revision > f.agent.revision);
        assert!(f.authority.receiver_cancelled());
        f.assert_pending_while_cancelled("stop_committed_then_receiver_cancelled")
            .await;
        f.cancel_after_fence.store(false, Ordering::SeqCst);
        f.replicas[f.owner]
            .coordinator
            .handoff(&f.authority, f.authority.revoke_transports())
            .await
            .unwrap();
        f.complete().await;
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn durable_control_background_and_domain_conflict() {
    for deleting in [false, true] {
        let f = Fixture::new(deleting).await;
        // Concurrent real worker on same Agent, plus heartbeat on both replicas.
        let worker = f.replicas[f.owner].worker.clone();
        let coordinator = f.replicas[f.owner].coordinator.clone();
        let id = f.agent.id.clone();
        let task = tokio::spawn(async move {
            for _ in 0..20 {
                let result = worker.run_one(&id, SystemTime::now()).await;
                assert!(
                    result.is_ok()
                        || matches!(
                            result,
                            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
                        )
                );
                coordinator.maintain().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let result = f
            .request("concurrent_worker_and_heartbeat", 1 - f.owner, 0, None)
            .await;
        assert_eq!(result["status"], 202, "{result}");
        task.await.unwrap();
        if deleting {
            f.request("worker_race_retry_after_quiescence", 1 - f.owner, 202, None)
                .await;
        }
        f.complete().await;
        f.close().await;
    }
    let mut f = Fixture::new(false).await;
    f.deleting = true;
    for ingress in [f.owner, 1 - f.owner] {
        f.request(
            "delete_live_domain_conflict",
            ingress,
            409,
            Some("agent_not_stopped"),
        )
        .await;
    }
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set; run serially"]
async fn durable_control_persistent_receiver_failure() {
    for deleting in [false, true] {
        let f = Fixture::new(deleting).await;
        let (first_receiver, _, first_server) = super::receiver(&f.authority).await;
        for ingress in [f.owner, 1 - f.owner] {
            f.request("persistent404_epoch1", ingress, 202, None).await;
        }
        let start = tokio::time::Instant::now();
        while f.ownership.owner(&f.agent.id).await.unwrap().is_some() {
            assert!(start.elapsed() < Duration::from_secs(22));
            for replica in &f.replicas {
                replica.coordinator.maintain().await.unwrap();
            }
            let result = f.replicas[f.owner]
                .coordinator
                .handoff(&f.authority, f.authority.revoke_transports())
                .await;
            assert!(result.is_err());
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // Same acquire path as background worker. A new attempt contacts the
        // still-broken receiver and cancels the newly acquired authority too.
        let next = f.replicas[f.owner]
            .coordinator
            .acquire(&f.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert!(next.token.epoch > f.authority.token.epoch);
        let (next_receiver, next_ack, next_server) = super::receiver(&next).await;
        for ingress in [f.owner, 1 - f.owner] {
            f.request("persistent404_epoch2", ingress, 202, None).await;
        }
        assert_eq!(f.h.stored(&f.agent.id).await.revision, f.agent.revision + 1);
        f.assert_pending_while_cancelled("persistent404_epoch2")
            .await;
        println!(
            "AM503_PERSISTENT {}",
            json!({"first_epoch":f.authority.token.epoch,"new_epoch":next.token.epoch,"wait_ms":start.elapsed().as_millis(),"first_receiver_retries":first_receiver.calls.load(Ordering::SeqCst),"both_epochs_cancelled":f.authority.receiver_cancelled() && next.receiver_cancelled()})
        );
        next_ack.store(true, Ordering::SeqCst);
        f.replicas[f.owner]
            .coordinator
            .handoff(&next, next.revoke_transports())
            .await
            .unwrap();
        f.request("persistent404_then_valid_recovery", 1 - f.owner, 202, None)
            .await;
        f.complete().await;
        assert_eq!(next_receiver.calls.load(Ordering::SeqCst), 1);
        first_server.abort();
        next_server.abort();
        f.close().await;
    }
}
