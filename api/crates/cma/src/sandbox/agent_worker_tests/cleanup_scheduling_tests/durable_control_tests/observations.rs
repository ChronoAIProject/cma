use super::{receiver_fixture::RetryStopBackend, *};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn public_paused_delete_accepts_positive_bson_integer_fences() {
    use super::{
        boundaries::{assert_paused_tombstones, seed_paused_delete_parent},
        ScopedDeleteFixture,
    };
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use axum::http::StatusCode;
    use mongodb::bson::{Bson, Document};

    for (fence, expected) in [
        (Bson::Int32(1), StatusCode::ACCEPTED),
        (Bson::Int64(1), StatusCode::ACCEPTED),
        (Bson::Int32(0), StatusCode::SERVICE_UNAVAILABLE),
        (Bson::Int64(-1), StatusCode::SERVICE_UNAVAILABLE),
        (Bson::String("1".into()), StatusCode::SERVICE_UNAVAILABLE),
        (Bson::Double(1.0), StatusCode::SERVICE_UNAVAILABLE),
        (
            Bson::Array(vec![Bson::Int32(1)]),
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let admitted = harness.admit("paused-delete-fence", Vec::new()).await;
        assert_eq!(
            fixture.run(&fixture.candidate(&admitted.id).await).await,
            ScheduleOutcome::Completed
        );
        let ready = harness.stored(&admitted.id).await;
        let home = seed_paused_delete_parent(&fixture, &ready).await;
        let sandboxes = fixture.database.collection::<Document>("sandboxes");
        let parent = doc! {"_id": ready.sandbox_id.as_str()};
        assert_eq!(
            sandboxes
                .update_one(parent.clone(), doc! {"$set": {"op_lease.op_fence": &fence}})
                .await
                .unwrap()
                .matched_count,
            1
        );

        let ledger =
            crate::store::open_operation_ledger(fixture.database.client(), fixture.database.name())
                .await
                .unwrap();
        let routes = crate::projections::AgentProjectionServices::new(
            layer1_public::agent_page::AgentPageOrigin::new("http://localhost").unwrap(),
            harness.store.clone(),
            Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default()),
            harness.registry.clone(),
            Arc::new(Resources),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        )
        .router(Arc::new(ledger));
        let before = fixture.row(&ready.id).await;
        let parent_before = sandboxes.find_one(parent.clone()).await.unwrap().unwrap();
        let requests_before = harness.backend.requests().await.len();
        let result = delete_paused_agent(&routes, &ready, "paused-delete").await;
        assert_eq!(result, expected, "stored fence {fence:?}");
        if expected == StatusCode::ACCEPTED {
            assert_eq!(harness.stored(&ready.id).await.status, AgentStatus::Deleted);
            let settled = fixture.row(&ready.id).await;
            let finality = settled.get_document("agent_delete_finality").unwrap();
            assert_eq!(finality.get_str("kind").unwrap(), "offline");
            assert_eq!(finality.get_i64("sandbox_fence").unwrap(), 1);
            for key in ["paused-delete", "paused-delete-retry"] {
                assert_eq!(delete_paused_agent(&routes, &ready, key).await, expected);
            }
            assert_eq!(fixture.row(&ready.id).await, settled);
            assert_paused_tombstones(&fixture, &ready, &home).await;
        } else {
            assert_eq!(fixture.row(&ready.id).await, before);
            assert_eq!(
                sandboxes.find_one(parent).await.unwrap().unwrap(),
                parent_before
            );
        }
        assert_eq!(harness.backend.requests().await.len(), requests_before);
        fixture.database.drop().await.unwrap();
    }
}

async fn delete_paused_agent(routes: &Router, agent: &Agent, key: &str) -> axum::http::StatusCode {
    use axum::{body::Body, http::Request};
    use layer2_core::{Authorization, Capability};
    use tower::ServiceExt;

    let mut request = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/v1/agents/{}", agent.id))
        .header("content-type", "application/json")
        .header("idempotency-key", key)
        .body(Body::from("{}"))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(agent.owner.clone()));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    routes.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_stop_retries_keep_the_admitted_origin_and_exact_history_tail() {
    use super::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::store::{AgentLogStore as _, AgentStopRequest};
    use mongodb::bson::Bson;

    let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(|backend| {
        Arc::new(RetryStopBackend(backend))
    })))
    .await;
    let harness = &fixture.harness;
    let agent = harness.admit("stop-retry-tail", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    let accepted = harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stopping = accepted.agent();
    let admitted_lease = fixture.lease(&agent.id).await;
    let tail = harness
        .store
        .agent_log_entry(&agent.id, stopping.conversation.last_seq)
        .await
        .unwrap()
        .expect("a started Agent has a durable history tail");
    let expected_digest = MongoSandboxStore::agent_control_retry_tail_digest(&tail).unwrap();

    fixture.run(&candidate).await;
    let next = harness.stored(&agent.id).await;
    let retry_lease = fixture.lease(&agent.id).await;
    let row = fixture.row(&agent.id).await;
    let retry = row.get_document("agent_control_retry").unwrap();
    assert_eq!(
        retry.get_str("failure_class").unwrap(),
        "agent_cleanup_unavailable"
    );
    assert_eq!(next.status, AgentStatus::Stopping);
    assert_eq!(next.revision, stopping.revision + 1);
    assert_eq!(next.work.attempts, stopping.work.attempts + 1);
    assert!(next.work.ready_at > next.updated_at);
    assert_eq!(row.get_str("work_ready_at").unwrap(), next.work.ready_at);
    assert_eq!(retry_lease.op_id, admitted_lease.op_id);
    assert_eq!(
        retry_lease.originating_fence(),
        admitted_lease.originating_fence()
    );
    assert_eq!(
        retry.get_i64("write_fence").unwrap(),
        i64::try_from(retry_lease.op_fence).unwrap()
    );
    assert_eq!(
        retry.get_i64("tail_seq").unwrap(),
        i64::try_from(tail.seq).unwrap()
    );
    assert_eq!(
        retry.get("tail_digest"),
        Some(&Bson::Binary(expected_digest))
    );
    assert_eq!(
        next.conversation.last_seq,
        stopping.conversation.last_seq + 1
    );
    assert_eq!(
        harness
            .store
            .agent_log_entry(&agent.id, tail.seq)
            .await
            .unwrap(),
        Some(tail)
    );
    let marker = harness
        .store
        .agent_log_entry(&agent.id, next.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(&marker.kind, AgentLogKind::ControlOperationFailed {
        op_kind, op_id, originating_fence, failure,
    } if *op_kind == retry_lease.op_kind && op_id == &retry_lease.op_id
        && *originating_fence == retry_lease.originating_fence()
        && failure.class == "agent_cleanup_unavailable")
    );
    assert_eq!(
        retry.get_i64("published_tail_seq").unwrap(),
        i64::try_from(marker.seq).unwrap()
    );
    assert_eq!(
        retry.get("published_tail_digest"),
        Some(&Bson::Binary(
            MongoSandboxStore::agent_control_retry_tail_digest(&marker).unwrap()
        ))
    );
    assert!(!row.contains_key("owner_stop_acknowledgement"));
    fixture.database.drop().await.unwrap();
}

#[path = "restart_history.rs"]
mod restart_history;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_restart_publishes_one_sandbox_ready_event() {
    for segmented in [false, true] {
        Box::pin(restart_history::exercise(segmented)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn terminal_runtime_rejection_fails_agent_and_worktree_atomically() {
    crate::sandbox::agent_worker_tests::cleanup_cases::exercise_terminal_runtime_rejection_fails_agent_and_worktree_atomically().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn deletion_after_rejected_creation_compensates_durable_intent() {
    crate::sandbox::agent_worker_tests::cleanup_cases::exercise_deletion_after_rejected_creation_compensates_durable_intent().await;
}
impl Fixture {
    pub(super) async fn request(
        &self,
        case: &str,
        ingress: usize,
        expected: u16,
        code: Option<&str>,
    ) -> Value {
        self.request_key(
            case,
            ingress,
            expected,
            code,
            &uuid::Uuid::new_v4().to_string(),
        )
        .await
    }

    pub(super) async fn request_key(
        &self,
        case: &str,
        ingress: usize,
        expected: u16,
        code: Option<&str>,
        key: &str,
    ) -> Value {
        let receipt_before = self.control_receipt().await;
        let before = self.h.stored(&self.agent.id).await;
        let entries: usize = self
            .replicas
            .iter()
            .map(|r| r.entered.load(Ordering::SeqCst))
            .sum();
        let before_ownership = self.ownership_io.load(Ordering::SeqCst);
        let start = std::time::Instant::now();
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap()
            .request(
                if self.deleting {
                    Method::DELETE
                } else {
                    Method::POST
                },
                format!(
                    "{}/api/v1/agents/{}{}",
                    self.replicas[ingress].address,
                    self.agent.id,
                    if self.deleting { "" } else { "/stop" }
                ),
            )
            .header("idempotency-key", key)
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let body = response.text().await.unwrap();
        let body: Value = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&body).unwrap()
        };
        if case != "concurrent_worker_and_heartbeat" {
            assert_eq!(
                self.ownership_io.load(Ordering::SeqCst),
                before_ownership,
                "public durable admission must not query, claim or mutate owner custody"
            );
        }
        let after = self.h.stored(&self.agent.id).await;
        let lease = self.ownership.owner(&self.agent.id).await.unwrap();
        let row = self
            .admin
            .database(&self.name)
            .collection::<mongodb::bson::Document>("agents")
            .find_one(doc! {"_id":self.agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let log_format = row.get_str("agent_log_format").unwrap_or("legacy");
        assert_eq!(
            self.replicas
                .iter()
                .map(|r| r.entered.load(Ordering::SeqCst))
                .sum::<usize>()
                - entries,
            1,
            "direct admission enters only the ingress handler"
        );
        let receipt_after = self.control_receipt().await;
        if status == 202 {
            let receipt = receipt_after
                .as_ref()
                .expect("202 has a durable control receipt");
            assert!(receipt.get_i64("scheduled_revision").unwrap() as u64 <= after.revision);
            if receipt_before.is_some() {
                assert_eq!(receipt_after, receipt_before);
            }
            self.completed_response(key, 202).await;
        } else if status == 503 || status == 409 {
            assert_eq!(
                receipt_after, receipt_before,
                "refusal must not invent admission"
            );
        }
        let value = json!({"case":case,"method":if self.deleting {"DELETE"} else {"STOP"},"ingress":if ingress==self.owner {"owner"} else {"non_owner"}, "status":status,"body":body,"elapsed_ms":start.elapsed().as_millis(),"handler_entries":self.replicas.iter().map(|r|r.entered.load(Ordering::SeqCst)).sum::<usize>()-entries,"before_revision":before.revision,"after_revision":after.revision,"status_after":format!("{:?}",after.status),"work_after":after.operation_lease().map(|lease| lease.op_kind),"durable_lease_live":lease.is_some(),"epoch":lease.map(|l|l.token.epoch),"original_authority_cancelled":self.authority.receiver_cancelled(),"failed_mongo_commands":self.failed_commands.load(Ordering::SeqCst),"log_format":log_format});
        println!("AM503_RESULT {value}");
        if expected != 0 {
            assert_eq!(status, expected, "{value}");
        }
        if let Some(code) = code {
            assert_eq!(body["code"], code, "{value}");
        }
        value
    }
    pub(super) async fn complete(&self) {
        for _ in 0..8 {
            for replica in &self.replicas {
                let result = replica
                    .worker
                    .run_one(&self.agent.id, SystemTime::now())
                    .await;
                assert!(
                    result.is_ok()
                        || matches!(
                            result,
                            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
                        ),
                    "unexpected worker error: {result:?}"
                );
            }
            let agent = self.h.stored(&self.agent.id).await;
            if agent.work.is_settled()
                && agent.status
                    == if self.deleting {
                        AgentStatus::Deleted
                    } else {
                        AgentStatus::Stopped
                    }
            {
                let runtime = self.h.backend.snapshot(&self.h.runtime).await.unwrap();
                let slot = AgentSlot::new(agent.id.as_str());
                assert!(!runtime.agents.contains_key(&slot));
                assert_eq!(runtime.homes.contains_key(&slot), !self.deleting);
                let workspace = self
                    .h
                    .store
                    .get_workspace(&agent.workspace_id)
                    .await
                    .unwrap()
                    .unwrap();
                let worktree = self
                    .h
                    .store
                    .get_worktree(&agent.worktree_id)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    runtime
                        .worktrees
                        .contains_key(&(workspace.name, worktree.name)),
                    !self.deleting,
                );
                println!(
                    "AM503_EFFECTS {}",
                    json!({"process_absent":true,"home_retained":!self.deleting,"worktree_retained":!self.deleting})
                );
                println!(
                    "AM503_COMPLETION {}",
                    json!({"method":if self.deleting {"DELETE"} else {"STOP"},"status":format!("{:?}",agent.status),"work":"None","revision":agent.revision})
                );
                return;
            }
        }
        panic!(
            "cleanup did not complete: {:?}",
            self.h.stored(&self.agent.id).await.operation_lease()
        );
    }
    pub(super) async fn assert_pending_while_cancelled(&self, case: &str) {
        let before = self.h.stored(&self.agent.id).await;
        for replica in &self.replicas {
            let result = replica
                .worker
                .run_one(&self.agent.id, SystemTime::now())
                .await;
            assert!(
                matches!(
                    result,
                    Ok(false) | Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
                ),
                "cancelled worker unexpectedly progressed: {result:?}"
            );
        }
        let after = self.h.stored(&self.agent.id).await;
        assert_eq!(before.revision, after.revision);
        let expected = if self.deleting {
            MajorOpKind::DeleteAgent
        } else {
            MajorOpKind::StopAgent
        };
        assert_eq!(
            after.operation_lease().map(|lease| lease.op_kind),
            Some(expected)
        );
        println!(
            "AM503_PENDING {}",
            json!({"case":case,"method":if self.deleting {"DELETE"} else {"STOP"},"status":format!("{:?}",after.status),"work":after.operation_lease().map(|lease| lease.op_kind),"no_worker_progress":true,"revision":after.revision})
        );
    }
    pub(super) async fn acquire_successor_for_worker(&self) {
        assert!(
            self.ownership
                .owner(&self.agent.id)
                .await
                .unwrap()
                .is_none(),
            "public admission must not claim ownership on develop"
        );
        let successor = self.replicas[self.owner]
            .coordinator
            .acquire(&self.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert!(successor.token.epoch > self.authority.token.epoch);
        println!(
            "AM503_WORKER_ACQUIRE {}",
            json!({"epoch":successor.token.epoch,"public_requests_did_not_acquire":true})
        );
    }
    pub(super) async fn close(self) {
        measurements::settle(&self.usage).await;
        self.usage.lock().unwrap().report(self.deleting);
        self.admin.database(&self.name).drop().await.unwrap();
    }
    pub(super) async fn fail_commands(
        &self,
        data: mongodb::bson::Document,
        mode: mongodb::bson::Bson,
    ) {
        let mut data = data;
        data.insert("appName", &self.app_name);
        self.admin
            .database("admin")
            .run_command(doc! {"configureFailPoint":"failCommand", "mode":mode, "data":data})
            .await
            .unwrap();
    }
    pub(super) async fn disable_failpoint(&self) {
        self.admin
            .database("admin")
            .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
            .await
            .unwrap();
    }
}
