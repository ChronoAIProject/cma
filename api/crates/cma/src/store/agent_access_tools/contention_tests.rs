use layer2_core::sandbox::AgentCreationProvenanceExt;
use std::time::Duration;

use layer2_core::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
use layer2_core::resource_access::{ResourceAccessSnapshot, ResourceLineage, ResourceOwner};
use layer2_core::sandbox::store::{
    AgentAdmissionStore as _, AgentProvenanceSnapshot, AgentProvenanceStore as _, AgentStore as _,
};
use layer2_core::sandbox::AgentStopReason;
use tokio::time::Instant;

use super::commit_receipt::{
    classify_receipt_match, reconcile_until_deadline, ProbeOutcome, ReceiptMatch,
    ReceiptResolution, UnknownCommitProbe,
};
use super::execution::{bounded_retry_sleep, retry_delay};
use super::records::WrittenReceipt;
use super::tests::{key, persisted, publish, request, startup_lease, write_open_fence};
use super::*;

fn sample_open_record() -> OpenRecord {
    let mut sandbox = fixtures::sandbox("receipt");
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "receipt-runtime".into(),
        runtime_version: "retained-image".into(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
        bound_at: fixtures::NOW.into(),
    });
    sandbox.lifecycle.runtime_generation_high_water = 1;
    let workspace = fixtures::workspace(&sandbox, "receipt");
    let creation = fixtures::admission(&workspace, "receipt")
        .materialize(&workspace)
        .unwrap();
    let provenance = AgentCreationProvenance::for_admission(
        &creation.agent,
        &sandbox,
        ResourceOwner::Person {
            subject: sandbox.owner.clone(),
        },
        None,
    )
    .unwrap();
    let mut agent = creation.agent;
    let lease = startup_lease(&agent, "receipt-worker");
    agent.hydrate_operation_lease(Some(lease));
    let snapshot = AgentProvenanceSnapshot {
        resource: ResourceAccessSnapshot {
            lineage: ResourceLineage {
                sandbox,
                workspace: Some(workspace),
                worktree: Some(creation.worktree),
                agent: Some(agent),
            },
            policy: None,
            shares: vec![],
        },
        creation: Some(provenance),
        first_log: Some(creation.initial_log),
    };
    let runtime = RuntimeHandle("receipt-runtime".into());
    let scope = validation::scope(&snapshot, &runtime).ok().unwrap();
    OpenRecord {
        authority: 0,
        transport_origin: None,
        scope,
        request: request(&snapshot),
        fence: 1,
        numbered: None,
        conversation: None,
    }
}

#[test]
fn retry_backoff_uses_bounded_jitter_and_never_sleeps_past_original_deadline() {
    let now = Instant::now();
    assert_eq!(retry_delay(0, 42), Duration::ZERO);
    for attempt in 1..=10 {
        let delay = retry_delay(attempt, 0xdead_beef_cafe_babe);
        assert!(delay >= Duration::from_millis(20));
        assert!(delay <= Duration::from_millis(351));
    }
    let tight_deadline = now + Duration::from_millis(10);
    assert_eq!(bounded_retry_sleep(1, 0, now, tight_deadline), None);
    assert_eq!(bounded_retry_sleep(1, 0, now, now), None);

    let ample_deadline = now + Duration::from_millis(500);
    let sleep = bounded_retry_sleep(1, 0, now, ample_deadline).unwrap();
    assert!(now + sleep < ample_deadline);
}

#[test]
fn unknown_commit_receipt_classification_requires_exact_open_record_fields() {
    let expected = sample_open_record();
    let transitioned = WrittenReceipt {
        record_id: "receipt-id".into(),
        expected: expected.clone(),
        transitioned: true,
    };
    let unchanged = WrittenReceipt {
        record_id: "receipt-id".into(),
        expected: expected.clone(),
        transitioned: false,
    };

    assert_eq!(
        classify_receipt_match(&transitioned, None),
        ReceiptMatch::Missing
    );
    assert_eq!(
        classify_receipt_match(&transitioned, Some(&expected)),
        ReceiptMatch::MatchedTransitioned
    );
    assert_eq!(
        classify_receipt_match(&unchanged, Some(&expected)),
        ReceiptMatch::MatchedUnchanged
    );

    let mut wrong_authority = expected.clone();
    wrong_authority.authority = 1;
    let mut wrong_fence = expected.clone();
    wrong_fence.fence = 2;
    let mut wrong_conversation = expected.clone();
    wrong_conversation.conversation = Some("conv-other".into());
    let mut wrong_origin = expected.clone();
    wrong_origin.transport_origin = Some("https://other.example.test/".into());
    let mut wrong_request = expected.clone();
    wrong_request.request.request_sha256 = "f".repeat(64);
    let mut wrong_runtime = expected.clone();
    wrong_runtime.scope.runtime.provision_generation = Some(2);

    for mismatched in [
        wrong_authority,
        wrong_fence,
        wrong_conversation,
        wrong_origin,
        wrong_request,
        wrong_runtime,
    ] {
        assert_eq!(
            classify_receipt_match(&transitioned, Some(&mismatched)),
            ReceiptMatch::Mismatched
        );
    }
}

#[tokio::test(start_paused = true)]
async fn unknown_commit_missing_and_mismatched_receipts_reconcile_read_only_until_deadline() {
    struct ScriptedProbe {
        expected: WrittenReceipt,
        responses: Vec<Option<OpenRecord>>,
        delay: Option<Duration>,
        reads: usize,
        enrollment_txns: usize,
    }

    impl UnknownCommitProbe for ScriptedProbe {
        async fn probe(&mut self, _remaining: Duration) -> ProbeOutcome {
            self.reads += 1;
            if let Some(delay) = self.delay {
                tokio::time::sleep(delay).await;
            }
            let actual = self
                .responses
                .get(self.reads.saturating_sub(1))
                .or_else(|| self.responses.last())
                .and_then(Option::as_ref);
            match classify_receipt_match(&self.expected, actual) {
                ReceiptMatch::MatchedTransitioned | ReceiptMatch::MatchedUnchanged => {
                    ProbeOutcome::Resolved(ReceiptResolution::Committed)
                }
                ReceiptMatch::Missing => ProbeOutcome::Missing,
                ReceiptMatch::Mismatched => ProbeOutcome::Mismatched,
            }
        }
    }

    let expected = sample_open_record();
    let agent_id = expected.scope.creation.agent_id.clone();
    let receipt = WrittenReceipt {
        record_id: "receipt-id".into(),
        expected: expected.clone(),
        transitioned: true,
    };

    // Missing durable receipt after an unknown commit: read-only reconciliation only,
    // returns Indeterminate at deadline expiry, never starts a second enrollment txn.
    let budget = Duration::from_millis(250);
    let started = Instant::now();
    let mut missing_probe = ScriptedProbe {
        expected: receipt.clone(),
        responses: vec![None],
        delay: None,
        reads: 0,
        enrollment_txns: 1,
    };
    let resolution =
        reconcile_until_deadline(&agent_id, started + budget, &mut missing_probe).await;
    assert_eq!(resolution, ReceiptResolution::Indeterminate);
    assert!(missing_probe.reads >= 2);
    assert_eq!(missing_probe.enrollment_txns, 1);
    assert!(started.elapsed() <= budget);

    // Mismatched durable receipt after an unknown commit: also indeterminate,
    // never classified as confirmed-aborted and never starts a second enrollment txn.
    let mut mismatched = expected.clone();
    mismatched.conversation = Some("other-conversation".into());
    let started = Instant::now();
    let mut mismatched_probe = ScriptedProbe {
        expected: receipt.clone(),
        responses: vec![Some(mismatched)],
        delay: None,
        reads: 0,
        enrollment_txns: 1,
    };
    let resolution =
        reconcile_until_deadline(&agent_id, started + budget, &mut mismatched_probe).await;
    assert_eq!(resolution, ReceiptResolution::Indeterminate);
    assert!(mismatched_probe.reads >= 2);
    assert_eq!(mismatched_probe.enrollment_txns, 1);
    assert!(started.elapsed() <= budget);

    // Delayed DB read probe is cut off strictly at the original deadline.
    let started = Instant::now();
    let mut delayed_probe = ScriptedProbe {
        expected: receipt.clone(),
        responses: vec![Some(expected.clone())],
        delay: Some(Duration::from_secs(10)),
        reads: 0,
        enrollment_txns: 1,
    };
    let resolution =
        reconcile_until_deadline(&agent_id, started + budget, &mut delayed_probe).await;
    assert_eq!(resolution, ReceiptResolution::Indeterminate);
    assert_eq!(delayed_probe.reads, 1);
    assert_eq!(started.elapsed(), budget);

    // Commit propagating before deadline settles on a later read-only probe.
    let started = Instant::now();
    let mut settling_probe = ScriptedProbe {
        expected: receipt,
        responses: vec![None, None, Some(expected)],
        delay: None,
        reads: 0,
        enrollment_txns: 1,
    };
    let resolution =
        reconcile_until_deadline(&agent_id, started + budget, &mut settling_probe).await;
    assert_eq!(resolution, ReceiptResolution::Committed);
    assert_eq!(settling_probe.reads, 3);
    assert_eq!(settling_probe.enrollment_txns, 1);
    assert!(started.elapsed() < budget);
}

#[tokio::test]
async fn delayed_db_releases_parent_sandbox_lock_within_original_deadline() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::audit_handles(
        &client,
        "cma_access_delayed_db_unit",
    ));
    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap()
            .with_operation_deadline(Duration::from_millis(80));
    let record = sample_open_record();
    let agent_id = record.scope.creation.agent_id.clone();
    let parent_id = record.scope.creation.sandbox_id.clone();
    let runtime = RuntimeHandle(record.scope.runtime.runtime_id.clone());
    let provenance = layer3_adapter::wire::v4::MutationProvenance {
        originating_fence: 1,
        runtime: layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: parent_id.0.clone(),
            generation: 1,
            home_identity: "a".repeat(64),
            boot_id: "b".repeat(32),
        },
        workspace_id: Some(record.scope.creation.workspace_id.0.clone()),
    };
    let payload_sha256 = "c".repeat(64);
    let open = NumberedAccessToolOpen {
        attachment: &record.request,
        payload_sha256: &payload_sha256,
        provenance: &provenance,
        authority_fence: 1,
    };

    let started = Instant::now();
    let result = source.resolve_numbered(&runtime, &open).await;
    let elapsed = started.elapsed();
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert!(
        elapsed < Duration::from_secs(1),
        "delayed DB must return within original deadline budget: elapsed={elapsed:?}"
    );
    assert!(
        store
            .agent_writes
            .lock_sandbox_until(&parent_id, Instant::now() + Duration::from_millis(50))
            .await
            .is_some(),
        "parent Sandbox lock must be released within original deadline"
    );
    assert!(
        store
            .agent_writes
            .lock_until(&agent_id, Instant::now() + Duration::from_millis(50))
            .await
            .is_some(),
        "Agent lock must be released within original deadline"
    );
}

#[tokio::test]
async fn parent_admission_timeout_is_bounded_by_original_absolute_deadline() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::audit_handles(
        &client,
        "cma_access_deadline_unit",
    ));
    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap()
            .with_operation_deadline(Duration::from_millis(60));
    let record = sample_open_record();
    let parent_id = record.scope.creation.sandbox_id.clone();
    let _held = store
        .agent_writes
        .lock_sandbox_until(&parent_id, Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    let runtime = RuntimeHandle(record.scope.runtime.runtime_id.clone());
    let provenance = layer3_adapter::wire::v4::MutationProvenance {
        originating_fence: 1,
        runtime: layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: parent_id.0.clone(),
            generation: 1,
            home_identity: "a".repeat(64),
            boot_id: "b".repeat(32),
        },
        workspace_id: Some(record.scope.creation.workspace_id.0.clone()),
    };
    let payload_sha256 = "c".repeat(64);
    let open = NumberedAccessToolOpen {
        attachment: &record.request,
        payload_sha256: &payload_sha256,
        provenance: &provenance,
        authority_fence: 1,
    };
    let started = Instant::now();
    let result = source.resolve_numbered(&runtime, &open).await;
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "deadline must bound parent lock admission without stalling"
    );
}

#[tokio::test]
async fn revoked_owner_epoch_stops_before_opening_transaction() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::audit_handles(
        &client,
        "cma_access_owner_epoch_unit",
    ));
    let source = MongoAgentAccessToolSource::new(store, "https://control.example.test", &key(9))
        .unwrap()
        .with_operation_deadline(Duration::from_secs(2));
    let record = sample_open_record();
    let agent_id = record.scope.creation.agent_id.clone();
    let runtime = RuntimeHandle(record.scope.runtime.runtime_id.clone());
    let authority = Authority::new(
        OwnershipToken {
            agent_id,
            instance_id: "am-unit".into(),
            epoch: 3,
            protocol: PROTOCOL_VERSION,
        },
        Instant::now() + Duration::from_secs(30),
    );
    let authority_for_run = authority.clone();
    let req = record.request;
    let outcome = authority
        .run(async move {
            authority_for_run.revoke();
            let err = source.resolve(&runtime, &req, 1).await;
            assert!(matches!(err, Err(AdapterError::Rejected(_))));
        })
        .await;
    assert!(outcome.is_err());
}

#[tokio::test]
async fn saturated_quarantine_capacity_returns_distinct_error_immediately_without_waiting_deadline()
{
    use crate::store::transaction_terminal::{
        join_cleanup, KillHook, QuarantineCapacity, QuarantinedSession,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::{watch, Notify};

    const CAPACITY: usize = 2;
    let options = mongodb::options::ClientOptions::parse("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let client = mongodb::Client::with_options(options.clone()).unwrap();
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
    let store = Arc::new(
        MongoSandboxStore::audit_handles(&client, "cma_access_quarantine_cap_unit")
            .with_transaction_quarantine(Arc::clone(&quarantine)),
    );
    // Keep the full default 4s operation deadline so any blocking wait would
    // be immediately obvious.
    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap();
    let record = sample_open_record();
    let agent_id = record.scope.creation.agent_id.clone();
    let parent_id = record.scope.creation.sandbox_id.clone();
    let runtime = RuntimeHandle(record.scope.runtime.runtime_id.clone());
    let capability = source.capability(&record.scope).ok().unwrap();
    let provenance = layer3_adapter::wire::v4::MutationProvenance {
        originating_fence: 1,
        runtime: layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: parent_id.0.clone(),
            generation: 1,
            home_identity: "a".repeat(64),
            boot_id: "b".repeat(32),
        },
        workspace_id: Some(record.scope.creation.workspace_id.0.clone()),
    };
    let payload_sha256 = "c".repeat(64);
    let open = NumberedAccessToolOpen {
        attachment: &record.request,
        payload_sha256: &payload_sha256,
        provenance: &provenance,
        authority_fence: 1,
    };

    join_cleanup(async {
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

        let started = Instant::now();
        let resolve_numbered = source.resolve_numbered(&runtime, &open).await;
        let resolve = source.resolve(&runtime, &record.request, 1).await;
        let authenticate = MongoAgentAccessToolSource::authenticate(&source, &capability).await;
        let setup = MongoAgentAccessToolSource::authenticate_setup(&source, &capability).await;
        let elapsed = started.elapsed();

        assert!(matches!(
            resolve_numbered,
            Err(AdapterError::TransactionCleanupCapacityExhausted)
        ));
        assert!(matches!(
            resolve,
            Err(AdapterError::TransactionCleanupCapacityExhausted)
        ));
        assert!(matches!(
            authenticate,
            Err(AdapterError::TransactionCleanupCapacityExhausted)
        ));
        assert!(matches!(
            setup,
            Err(AdapterError::TransactionCleanupCapacityExhausted)
        ));
        assert!(
            elapsed < Duration::from_millis(200),
            "saturated access-tool calls must return distinct capacity error immediately without waiting 4s deadline: elapsed={elapsed:?}"
        );
        assert!(
            store
                .agent_writes
                .lock_sandbox_until(&parent_id, Instant::now() + Duration::from_millis(50))
                .await
                .is_some(),
            "parent Sandbox lock must remain immediately acquirable while cleanup is saturated"
        );
        assert!(
            store
                .agent_writes
                .lock_until(&agent_id, Instant::now() + Duration::from_millis(50))
                .await
                .is_some(),
            "Agent lock must remain immediately acquirable while cleanup is saturated"
        );

        let _ = release_tx.send(true);
    })
    .await;

    assert_eq!(quarantine.retained_sessions(), 0);
    assert_eq!(quarantine.active_cleanup_tasks(), 0);
    assert_eq!(quarantine.available_slots(), CAPACITY);
    assert!(quarantine.try_reserve().is_ok());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_sibling_agents_sharing_parent_sandbox_coordinate_before_snapshot() {
    let (client, database, store, first_state) = persisted().await;
    let workspace = first_state.resource.lineage.workspace.clone().unwrap();
    let mut states = vec![first_state];
    for suffix in ["sib1", "sib2", "sib3"] {
        store
            .admit_agent(fixtures::admission(&workspace, suffix))
            .await
            .unwrap();
        let id = AgentId(format!("agt_admission_{suffix}"));
        let mut agent = store.get_agent(&id).await.unwrap().unwrap();
        let lease = startup_lease(&agent, "access-worker");
        agent.hydrate_operation_lease(Some(lease));
        agent.revision += 1;
        store.save_agent(1, agent.clone()).await.unwrap();
        write_open_fence(&store, &agent).await;
        states.push(store.agent_provenance_snapshot(&id).await.unwrap());
    }

    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap();
    let runtime = RuntimeHandle("access-runtime".into());

    // Fan out concurrent Resolve across all 4 sibling Agents in the same parent Sandbox.
    let mut resolves = tokio::task::JoinSet::new();
    for (index, state) in states.iter().enumerate() {
        let source = source.clone();
        let runtime = runtime.clone();
        let open = request(state);
        resolves.spawn(async move {
            let binding = source
                .resolve(&runtime, &open, 1)
                .await
                .unwrap()
                .expect("sibling Agent must enroll cleanly");
            (index, binding)
        });
    }
    let mut bindings = Vec::with_capacity(states.len());
    while let Some(joined) = resolves.join_next().await {
        bindings.push(joined.unwrap());
    }
    assert_eq!(bindings.len(), 4);

    // Fan out concurrent Confirm across all 4 sibling Agents sharing the same parent Sandbox.
    let mut confirms = tokio::task::JoinSet::new();
    for (index, binding) in bindings {
        let source = source.clone();
        let conversation = format!("native-sibling-{index}");
        confirms.spawn(async move {
            source
                .confirm_open(&binding, &conversation)
                .await
                .expect("sibling confirm_open must serialize on parent lock cleanly");
        });
    }
    while let Some(joined) = confirms.join_next().await {
        joined.unwrap();
    }

    assert_eq!(
        store
            .agent_access_tools
            .count_documents(doc! {})
            .await
            .unwrap(),
        4
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_unknown_commit_resolves_from_exact_durable_receipt_within_deadline() {
    let (client, database, store, state) = persisted().await;
    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap();
    let runtime = RuntimeHandle("access-runtime".into());
    let open = request(&state);
    let scope = validation::scope(&state, &runtime).ok().unwrap();
    let bearer = source.capability(&scope).ok().unwrap();
    let record_id = records::hash(&bearer);

    let expected_initial = OpenRecord {
        authority: 0,
        transport_origin: None,
        scope: scope.clone(),
        request: open.clone(),
        fence: 1,
        numbered: None,
        conversation: None,
    };
    let receipt_initial = WrittenReceipt {
        record_id: record_id.clone(),
        expected: expected_initial.clone(),
        transitioned: true,
    };

    // Missing before commit -> Indeterminate (never triggers a second enrollment write).
    let short_deadline = Instant::now() + Duration::from_millis(120);
    assert_eq!(
        source
            .resolve_unknown_commit(&receipt_initial, None, short_deadline)
            .await,
        ReceiptResolution::Indeterminate
    );

    // After Resolve commits durably -> exact receipt resolves Committed without replay.
    let deadline = Instant::now() + Duration::from_secs(2);
    let binding = source.resolve(&runtime, &open, 1).await.unwrap().unwrap();
    assert_eq!(
        source
            .resolve_unknown_commit(&receipt_initial, None, deadline)
            .await,
        ReceiptResolution::Committed
    );

    // Confirm receipt is mismatched before confirm_open runs -> Indeterminate, Committed once persisted.
    let mut expected_confirmed = expected_initial.clone();
    expected_confirmed.conversation = Some("original-native".into());
    let receipt_confirmed = WrittenReceipt {
        record_id: record_id.clone(),
        expected: expected_confirmed.clone(),
        transitioned: true,
    };
    let short_deadline = Instant::now() + Duration::from_millis(120);
    assert_eq!(
        source
            .resolve_unknown_commit(&receipt_confirmed, None, short_deadline)
            .await,
        ReceiptResolution::Indeterminate
    );
    source
        .confirm_open(&binding, "original-native")
        .await
        .unwrap();
    assert_eq!(
        source
            .resolve_unknown_commit(&receipt_confirmed, None, deadline)
            .await,
        ReceiptResolution::Committed
    );

    // Exhausted original deadline returns Indeterminate without exceeding budget.
    assert_eq!(
        source
            .resolve_unknown_commit(&receipt_confirmed, None, Instant::now())
            .await,
        ReceiptResolution::Indeterminate
    );

    // Holding the parent Sandbox lock past the operation deadline bounds admission.
    let parent_id = scope.creation.sandbox_id.clone();
    let held_parent = store
        .agent_writes
        .lock_sandbox_until(&parent_id, Instant::now() + Duration::from_secs(1))
        .await
        .unwrap();
    let short =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap()
            .with_operation_deadline(Duration::from_millis(80));
    let started = Instant::now();
    assert!(matches!(
        short.confirm_open(&binding, "original-native").await,
        Err(AdapterError::Unavailable(_))
    ));
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(held_parent);

    // Unchanged replay receipt revalidates lineage: live -> Committed, stopped -> Refused.
    let unchanged_confirmed = WrittenReceipt {
        record_id,
        expected: expected_confirmed,
        transitioned: false,
    };
    assert_eq!(
        source
            .resolve_unknown_commit(
                &unchanged_confirmed,
                None,
                Instant::now() + Duration::from_secs(2)
            )
            .await,
        ReceiptResolution::Committed
    );
    publish(&store, &scope.creation.agent_id).await;
    let mut stopped = store
        .get_agent(&scope.creation.agent_id)
        .await
        .unwrap()
        .unwrap();
    stopped.requested_stop_reason = Some(AgentStopReason::Owner);
    stopped.revision += 1;
    store
        .save_agent(stopped.revision - 1, stopped)
        .await
        .unwrap();
    assert_eq!(
        source
            .resolve_unknown_commit(
                &unchanged_confirmed,
                None,
                Instant::now() + Duration::from_secs(2)
            )
            .await,
        ReceiptResolution::Refused
    );

    client.database(&database).drop().await.unwrap();
}
