use super::*;

impl OutboxWorker {
    pub(crate) fn spawn_with_delayed_patrol(
        dependencies: OutboxDependencies,
        shutdown: watch::Receiver<bool>,
        first_patrol: Instant,
    ) -> JoinHandle<()> {
        Self::spawn_at(dependencies, shutdown, first_patrol)
    }
}

struct FixtureDispatch<'a> {
    deps: &'a OutboxDependencies,
    row: &'a DebtCandidate,
    current: &'a (dyn Fn() -> bool + Send + Sync),
}

impl AttemptEffect<OutboxDebtStore> for FixtureDispatch<'_> {
    async fn execute(self, claim: &mut ClaimToken) -> Result<DispatchOutcome, Failure> {
        dispatch(self.deps, self.row, claim, self.current).await
    }
}

impl OutboxDependencies {
    /// Claim and attempt one already discovered candidate exactly as the
    /// worker does after discovery.
    pub(crate) async fn attempt_discovered(
        &self,
        row: &DebtCandidate,
    ) -> Result<Option<Duration>, WriterError> {
        let current = || true;
        run_attempt(
            &self.store,
            row,
            "fixture-member",
            &current,
            FixtureDispatch {
                deps: self,
                row,
                current: &current,
            },
            now_ms,
        )
        .await
    }
}

#[test]
fn d4_outbox_backoffs_and_caps_at_60_seconds() {
    for (attempts, delay) in [
        (0, 1),
        (1, 2),
        (2, 5),
        (3, 15),
        (4, 30),
        (5, 60),
        (6, 60),
        (u64::MAX, 60),
    ] {
        assert_eq!(
            retry_at(10_000, attempts, AttemptError::Unavailable),
            AttemptResult::Retry {
                next_attempt_at_ms: 10_000 + 1_000 * delay,
                error: AttemptError::Unavailable,
            }
        );
    }
}

#[test]
fn outbox_clock_limits_and_settlement_accounting() {
    assert_eq!(
        add_duration(i64::MAX - 10, Duration::from_millis(20)),
        i64::MAX
    );
    assert_eq!(add_duration(-10, Duration::MAX), i64::MAX - 10);
    assert_eq!(remaining(-1, 1), Duration::ZERO);
    assert_eq!(
        remaining(i64::MAX, i64::MIN),
        Duration::from_millis(i64::MAX as u64)
    );
    assert_eq!(settled_elapsed(WriteDisposition::Superseded, 4, 10), None);
    assert_eq!(
        settled_elapsed(WriteDisposition::Applied(OutboxStatus::Pending), 4, 10),
        None
    );
    assert_eq!(
        settled_elapsed(WriteDisposition::Applied(OutboxStatus::Settled), 4, 10),
        Some(Duration::from_millis(6))
    );
    assert_eq!(
        settled_elapsed(WriteDisposition::Applied(OutboxStatus::Settled), 10, 4),
        Some(Duration::ZERO)
    );
    assert_eq!(poll_period(true), Duration::from_secs(10));
    assert_eq!(poll_period(false), Duration::from_secs(1));
}

mod mongo_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
    use layer2_core::{sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree};
    use mongodb::{
        bson::{doc, Document},
        Client, Database,
    };

    use super::*;
    use crate::auth::persistence::SecretValue;

    struct Fixture {
        db: Database,
        store: OutboxDebtStore,
    }

    impl Fixture {
        async fn open() -> Self {
            let client = Client::with_uri_str(
                std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required"),
            )
            .await
            .unwrap();
            let db = client.database(&format!("d4_outbox_{}", uuid::Uuid::new_v4().simple()));
            let store = OutboxDebtStore::new(&db);
            Self { db, store }
        }

        async fn insert(&self, sandbox: &str, status: &str, count: i64, due_ms: i64) {
            let kind = CompensationDebtKind::ChannelUnbind;
            let rows = (1..=count).map(|fence| {
                let op_id = format!("fixture-retirement-{fence}");
                let key = DeterministicKeyTree::new(sandbox, &op_id, fence as u64)
                    .compensation_debt_key(kind);
                doc! {
                    "_id": &key, "debt_key": &key, "kind": kind.as_str(), "status": status,
                    "resource_kind": "sandbox", "resource_id": sandbox,
                    "sandbox_id": sandbox, "owner_id": "fixture-owner",
                    "shard_id": i32::from(sandbox_shard_id(sandbox)),
                    "op_fence": fence, "op_id": op_id, "attempts": 0_i64,
                    "created_at_ms": due_ms, "next_attempt_at_ms": due_ms,
                    "payload": {"targets": [{
                        "channel_id": "fixture-channel", "connection_ref": "fixture-connection",
                        "binding_id": "fixture-binding", "version": 1_i64,
                    }]},
                }
            });
            self.db
                .collection::<Document>(OUTBOX_DEBTS)
                .insert_many(rows)
                .await
                .unwrap();
        }

        async fn row(&self, debt_key: &str) -> Document {
            self.db
                .collection::<Document>(OUTBOX_DEBTS)
                .find_one(doc! { "_id": debt_key })
                .await
                .unwrap()
                .expect("stored outbox row")
        }
    }

    fn route(
        member: &str,
    ) -> (
        Arc<crate::agent_manager::shard_router::ShardRouter>,
        DispatchRouting,
    ) {
        use layer2_core::agent_ownership::{
            ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
        };

        let (router, routing) = DispatchRouting::standalone(member.into());
        let started = Instant::now();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: 0,
                        members: vec![Member {
                            instance_id: member.into(),
                            protocol: PROTOCOL_VERSION,
                            relay_address: "http://fixture.invalid".into(),
                            expires_at_ms: 10_000,
                            draining: false,
                            owned_agents: 0,
                            max_owned_agents: 1,
                        }],
                    },
                    sample_started_at: started,
                    valid_until: started + Duration::from_secs(10),
                }),
                started,
            )
            .unwrap();
        (router, routing)
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn d4_outbox_filters_buckets_before_limit_and_caps_32_16() {
        let fixture = Fixture::open().await;
        let owned = "fixture-owned";
        let other = "fixture-other";
        assert_ne!(sandbox_shard_id(owned), sandbox_shard_id(other));
        let now = now_ms();
        fixture.insert(other, "pending", 48, now - 2_000).await;
        fixture.insert(owned, "pending", 48, now - 1_000).await;
        fixture
            .db
            .collection::<Document>(OUTBOX_DEBTS)
            .update_many(
                doc! {"sandbox_id": owned, "op_fence": {"$gt": 44_i64}},
                doc! {"$set": {"next_attempt_at_ms": now + 60_000}},
            )
            .await
            .unwrap();
        let active = AtomicUsize::new(0);
        let maximum = AtomicUsize::new(0);
        let claimed = AtomicUsize::new(0);
        run_batch(&fixture.store, &[sandbox_shard_id(owned)], now, |row| {
            let (active, maximum, claimed, store) = (&active, &maximum, &claimed, &fixture.store);
            async move {
                assert_eq!(row.sandbox_id, owned);
                let result = attempt(
                    store,
                    &row,
                    "fixture-member",
                    &|| true,
                    |_| async {
                        maximum
                            .fetch_max(active.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        claimed.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        Ok(AttemptResult::Settled {
                            evidence_id: "fixture-ack".into(),
                        })
                    },
                    now_ms,
                )
                .await
                .unwrap();
                assert!(result.is_some());
            }
        })
        .await
        .unwrap();
        assert_eq!(claimed.load(Ordering::SeqCst), 32);
        assert!(matches!(maximum.load(Ordering::SeqCst), 2..=16));
        fixture.db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn d4_outbox_dead_letter_does_not_block_same_shard() {
        let fixture = Fixture::open().await;
        let sandbox = "fixture-sandbox";
        let now = now_ms();
        fixture.insert(sandbox, "pending", 2, now - 1_000).await;
        let buckets = [sandbox_shard_id(sandbox)];
        let rows = fixture
            .store
            .due_in(&buckets, now, CLAIM_LIMIT)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        let first = attempt(
            &fixture.store,
            &rows[0],
            "fixture-member",
            &|| true,
            |_| async { Err(Failure::Permanent(AttemptError::AuthorityMismatch)) },
            now_ms,
        )
        .await
        .unwrap();
        assert!(first.is_none());
        let page = fixture
            .store
            .due_in(&buckets, now, CLAIM_LIMIT)
            .await
            .unwrap();
        assert_eq!(page, vec![rows[1].clone()]);
        let settled = attempt(
            &fixture.store,
            &page[0],
            "fixture-member",
            &|| true,
            |_| async {
                Ok(AttemptResult::Settled {
                    evidence_id: "fixture-ack".into(),
                })
            },
            now_ms,
        )
        .await
        .unwrap();
        assert!(settled.is_some());
        let inventory = fixture.store.inventory(&buckets).await.unwrap();
        for status in [OutboxStatus::DeadLetter, OutboxStatus::Settled] {
            assert!(inventory
                .iter()
                .any(|row| row.count == 1 && row.status == status));
        }
        fixture.db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn d4_outbox_expired_claim_and_membership_handoff_keep_effect_identity() {
        let fixture = Fixture::open().await;
        let sandbox = "fixture-handoff";
        let now = now_ms();
        fixture.insert(sandbox, "pending", 1, now - 1_000).await;
        let buckets = [sandbox_shard_id(sandbox)];
        let (old_router, old_routing) = route("departing-member");
        let old_view = old_routing.snapshot(Instant::now()).unwrap();
        let old_scope = old_view.work_scope().unwrap();
        let [row]: [DebtCandidate; 1] = fixture
            .store
            .due_in(old_scope.buckets, now, CLAIM_LIMIT)
            .await
            .unwrap()
            .try_into()
            .expect("one due row");
        let original_effect = row.effect_key("unbind", "fixture-target").unwrap();
        let expires = now + 500;
        let ClaimOutcome::Claimed(old) = fixture
            .store
            .claim_in(&row, old_scope.member_instance_id, now, expires)
            .await
            .unwrap()
        else {
            panic!("first claim");
        };
        old_router.drain();
        assert!(old_routing.snapshot(Instant::now()).is_none());
        let (_, successor_routing) = route("successor-member");
        let view = successor_routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        assert!(fixture
            .store
            .due_in(&[], now, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());
        assert!(fixture
            .store
            .due_in(&buckets, now, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());
        tokio::time::sleep(Duration::from_millis(550)).await;
        let store = OutboxDebtStore::new(&fixture.db);
        let rows = store
            .due_in(scope.buckets, now_ms(), CLAIM_LIMIT)
            .await
            .unwrap();
        let [successor] = rows.as_slice() else {
            panic!("expired claim must recover");
        };
        assert_eq!(successor.debt_key, old.debt_key);
        assert_eq!(
            successor.effect_key("unbind", "fixture-target").as_ref(),
            Some(&original_effect)
        );
        let settled = attempt(
            &store,
            successor,
            scope.member_instance_id,
            &|| {
                successor_routing
                    .snapshot(Instant::now())
                    .is_some_and(|current| {
                        current.placement_revision() == scope.placement_revision
                            && current.my_assigned_buckets().contains(&successor.shard_id)
                    })
            },
            |claim: &ClaimToken| {
                assert!(claim.revision > old.revision);
                assert_eq!(claim.member, "successor-member");
                std::future::ready(Ok(AttemptResult::Settled {
                    evidence_id: "fixture-successor".into(),
                }))
            },
            now_ms,
        )
        .await
        .unwrap();
        assert!(settled.is_some());
        assert_eq!(
            store
                .finish_claim(
                    &old,
                    AttemptResult::Settled {
                        evidence_id: "fixture-stale".into()
                    },
                    now
                )
                .await
                .unwrap(),
            WriteDisposition::Superseded
        );
        fixture.db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn d4_direct_mint_quiescence_defers_in_mongo_and_revokes_late_key_without_dead_letter() {
        use crate::dependency_test_support::Peer;
        use crate::outbox::credential::{
            deliver_with_schedule, CredentialSettlement, QuiescenceSchedule,
        };
        use crate::store::outbox_debts::{
            CredentialTarget, DebtResource, DebtWriter as _, DispatchReservation,
            Op1RollbackAuthority, Origin, PreparedMintIdentity,
        };
        use axum::http::Method;
        use layer2_core::{SandboxId, SubjectId};
        use serde_json::json;

        struct TestGrant;
        #[async_trait::async_trait]
        impl OwnerTokenSource for TestGrant {
            async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
                Ok(Some(SecretValue::new("synthetic-owner-bearer".into())))
            }
        }

        const TEST_QUIESCENCE_MS: i64 = 1_500;
        let test_schedule = QuiescenceSchedule {
            quiescence_ms: TEST_QUIESCENCE_MS,
            watch_initial_delay_ms: 800,
            watch_horizon_ms: 60_000,
        };

        let fixture = Fixture::open().await;
        let mut peer = Peer::start().await;
        let issuer = Arc::new(KeyIssuer::new(
            reqwest::Client::new(),
            &peer.origin,
            "fixture",
        ));

        // Part A: Real DebtWriter put_guard (60s-old Create admission) ->
        // record_mint_dispatch_intent -> activate_guard (RollbackActivated)
        // must anchor quiescence to activation/dispatch, NOT old Create time,
        // refuse pre-due polls/claims without DB mutation, and revoke a late key
        // once the persisted next_attempt_at_ms naturally becomes due.
        let sandbox = "fixture-direct-mint-old-guard";
        let owner = "fixture-owner";
        let op_id = "fixture-create-old-guard";
        let key_id = "fixture-late-direct-key";
        let digest = "a".repeat(64);
        let origin = Origin {
            resource: DebtResource::Sandbox(SandboxId(sandbox.into())),
            sandbox_id: SandboxId(sandbox.into()),
            owner_id: SubjectId::new(owner),
            op_id: op_id.into(),
            op_fence: 1,
            write_fence: 1,
        };
        let mint_key = DeterministicKeyTree::new(sandbox, op_id, 1).credential_issuance_key();
        let old_create_ms = fixture.store.server_time_ms().await.unwrap() - 60_000;
        fixture.db.create_collection(OUTBOX_DEBTS).await.unwrap();
        let sandboxes = fixture.db.collection::<Document>("sandboxes");
        sandboxes
            .insert_one(doc! {
                "_id": sandbox, "owner": owner, "status": "provisioning", "revision": 1_i64,
                "op_lease": {
                    "op_id": op_id, "op_kind": "provision_sandbox",
                    "phase": "executing", "op_fence": 1_i64,
                },
            })
            .await
            .unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let guard = fixture
            .store
            .put_guard(&mut tx, &origin, &mint_key, old_create_ms)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        assert_eq!(
            fixture
                .store
                .record_mint_dispatch_intent(
                    &mut tx,
                    &guard,
                    &PreparedMintIdentity {
                        provider_identity: issuer.provider_identity(),
                        request_digest: digest.clone(),
                    },
                )
                .await
                .unwrap(),
            DispatchReservation::Reserved
        );
        tx.commit_transaction().await.unwrap();

        let rollback_now_ms = fixture.store.server_time_ms().await.unwrap();
        sandboxes
            .update_one(
                doc! { "_id": sandbox },
                doc! { "$set": {
                    "status": "failed", "owner_slot_released": true,
                    "op_lease.phase": "fencing_rollback",
                } },
            )
            .await
            .unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        fixture
            .store
            .activate_guard(&mut tx, &guard, &Op1RollbackAuthority::for_test(), rollback_now_ms)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();

        let activated = fixture.row(&guard.debt_key).await;
        assert_eq!(activated.get_i64("created_at_ms").unwrap(), old_create_ms);
        assert!(activated.get_i64("mint_dispatched_at_ms").unwrap() > old_create_ms);
        assert_eq!(
            activated.get_i64("pending_activated_at_ms").unwrap(),
            rollback_now_ms
        );

        let buckets = [sandbox_shard_id(sandbox)];
        let [row]: [DebtCandidate; 1] = fixture
            .store
            .due_in(
                &buckets,
                fixture.store.server_time_ms().await.unwrap(),
                CLAIM_LIMIT,
            )
            .await
            .unwrap()
            .try_into()
            .expect("one due activated guard debt");
        let anchor_ms = row
            .mint_quiescence_anchor_ms
            .expect("activation anchor populated");
        assert!(anchor_ms >= rollback_now_ms);
        let DebtPayload::Credentials(targets) = row.payload.clone() else {
            panic!("expected credential payload");
        };
        let expected_due_ms = anchor_ms + TEST_QUIESCENCE_MS;

        let effects = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store1 = fixture.store.clone();
        let row1 = row.clone();
        let target1 = targets.clone();
        let task1 = tokio::spawn(async move {
            attempt(
                &store1,
                &row1,
                "fixture-member",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects),
                        &store1,
                        &row1,
                        &target1,
                        &|| true,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            ex.json(json!({ "keys": [] }));
        }
        assert_eq!(task1.await.unwrap().unwrap(), None);
        let deferred = fixture.row(&guard.debt_key).await;
        assert_eq!(deferred.get_str("status").unwrap(), "pending");
        assert_eq!(deferred.get_i64("attempts").unwrap(), 1);
        let persisted_due_ms = deferred.get_i64("next_attempt_at_ms").unwrap();
        assert!(persisted_due_ms >= expected_due_ms);
        assert_eq!(deferred.get_str("last_error").unwrap(), "unavailable");
        assert!(deferred.get("settlement").is_none());

        // Worker 1 has finished and dropped after the pending deferred write;
        // reopen the same store through a fresh MongoDB client ("restart").
        // Pre-due scans and claims MUST skip the row (zero DB mutation of
        // next_attempt_at_ms).
        let reopened_client = Client::with_uri_str(
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required"),
        )
        .await
        .unwrap();
        let reopened_db = reopened_client.database(fixture.db.name());
        let reopened_store = OutboxDebtStore::new(&reopened_db);

        assert!(reopened_store
            .due_in(&buckets, persisted_due_ms - 1, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());
        let pre_due_now = reopened_store.server_time_ms().await.unwrap();
        if pre_due_now < persisted_due_ms {
            assert!(reopened_store
                .due_in(&buckets, pre_due_now, CLAIM_LIMIT)
                .await
                .unwrap()
                .is_empty());
            assert_eq!(
                reopened_store
                    .claim_in(
                        &row,
                        "fixture-restarted-member",
                        pre_due_now,
                        pre_due_now + 30_000
                    )
                    .await
                    .unwrap(),
                ClaimOutcome::Superseded
            );
        }

        // Wait naturally for real MongoDB server time to pass persisted_due_ms.
        let row2 = loop {
            let server_now = reopened_store.server_time_ms().await.unwrap();
            if server_now >= persisted_due_ms {
                let due = reopened_store
                    .due_in(&buckets, server_now, CLAIM_LIMIT)
                    .await
                    .unwrap();
                if let [candidate] = due.as_slice() {
                    break candidate.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(row2.next_attempt_at_ms, persisted_due_ms);

        // Provider 503 failure after natural due time MUST retain the debt
        // pending (no settlement) and schedule normal retry backoff.
        let effects_fail = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store_fail = reopened_store.clone();
        let target_fail = targets.clone();
        let task_fail = tokio::spawn(async move {
            attempt(
                &store_fail,
                &row2,
                "fixture-restarted-member",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects_fail),
                        &store_fail,
                        &row2,
                        &target_fail,
                        &|| true,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        let failed_get = peer.next().await;
        assert_eq!(failed_get.method, Method::GET);
        assert!(reopened_store.server_time_ms().await.unwrap() >= persisted_due_ms);
        failed_get.respond(503, "");
        assert_eq!(task_fail.await.unwrap().unwrap(), None);
        let retained_after_503 = fixture.row(&guard.debt_key).await;
        assert_eq!(retained_after_503.get_str("status").unwrap(), "pending");
        assert_eq!(retained_after_503.get_i64("attempts").unwrap(), 2);
        assert!(retained_after_503.get("settlement").is_none());
        let retry_due_ms = retained_after_503.get_i64("next_attempt_at_ms").unwrap();

        // Wait naturally for the retry backoff to become due (no DB overwrite),
        // then observe and revoke the late key and settle cleanly.
        let row3 = loop {
            let server_now = reopened_store.server_time_ms().await.unwrap();
            if server_now >= retry_due_ms {
                let due = reopened_store
                    .due_in(&buckets, server_now, CLAIM_LIMIT)
                    .await
                    .unwrap();
                if let [candidate] = due.as_slice() {
                    break candidate.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(row3.next_attempt_at_ms, retry_due_ms);

        let effects2 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store2 = reopened_store.clone();
        let target2 = targets;
        let task2 = tokio::spawn(async move {
            attempt(
                &store2,
                &row3,
                "fixture-restarted-member",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects2),
                        &store2,
                        &row3,
                        &target2,
                        &|| true,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        let list1 = peer.next().await;
        assert_eq!(list1.method, Method::GET);
        assert!(reopened_store.server_time_ms().await.unwrap() >= persisted_due_ms);
        list1.json(json!({
            "keys": [{ "id": key_id, "name": format!("cma:fixture:{}", mint_key.as_str()) }]
        }));
        let del = peer.next().await;
        assert_eq!(del.method, Method::DELETE);
        assert_eq!(del.uri.path(), format!("/api/v1/api-keys/{key_id}"));
        del.respond(204, "");
        let list2 = peer.next().await;
        assert_eq!(list2.method, Method::GET);
        list2.json(json!({ "keys": [] }));
        assert!(task2.await.unwrap().unwrap().is_some());
        let settled = fixture.row(&guard.debt_key).await;
        assert_eq!(settled.get_str("status").unwrap(), "settled");
        assert!(settled.get_document("settlement").is_ok());
        assert_eq!(
            peer.count_route("DELETE", &format!("/api/v1/api-keys/{key_id}")),
            1
        );

        // Part B: Legacy/pre-patch row without pending_activated_at_ms and a
        // 60s-old created_at_ms defers conservatively, persists its anchor on
        // attempt 1, refuses pre-due polls, and settles naturally as absent.
        let legacy_sandbox = "fixture-direct-mint-legacy";
        let legacy_op = "fixture-retire-legacy-mint";
        let legacy_mint = "mint_00000000-0000-4000-8000-000000000098";
        let legacy_key = DeterministicKeyTree::new(legacy_sandbox, legacy_op, 2)
            .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
        let legacy_target = CredentialTarget::Mint {
            mint_op_id: legacy_mint.into(),
            provider_identity: issuer.provider_identity(),
            request_digest: digest,
        };
        let legacy_target_doc = mongodb::bson::serialize_to_document(&legacy_target).unwrap();
        let pre_legacy_ms = fixture.store.server_time_ms().await.unwrap();
        let legacy_created_ms = pre_legacy_ms - 60_000;
        fixture
            .db
            .collection::<Document>(OUTBOX_DEBTS)
            .insert_one(doc! {
                "_id": &legacy_key, "debt_key": &legacy_key,
                "kind": CompensationDebtKind::CredentialRevoke.as_str(),
                "resource_kind": "sandbox", "resource_id": legacy_sandbox,
                "sandbox_id": legacy_sandbox, "owner_id": owner,
                "op_id": legacy_op, "op_fence": 2_i64,
                "shard_id": i32::from(sandbox_shard_id(legacy_sandbox)),
                "status": "pending", "created_at_ms": legacy_created_ms,
                "next_attempt_at_ms": legacy_created_ms, "attempts": 0_i64,
                "payload": {"targets": [&legacy_target_doc]},
            })
            .await
            .unwrap();
        let legacy_buckets = [sandbox_shard_id(legacy_sandbox)];
        let [legacy_row]: [DebtCandidate; 1] = fixture
            .store
            .due_in(&legacy_buckets, pre_legacy_ms, CLAIM_LIMIT)
            .await
            .unwrap()
            .try_into()
            .expect("one due legacy direct-mint debt");
        assert_eq!(legacy_row.mint_quiescence_anchor_ms, None);

        let effects3 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store3 = fixture.store.clone();
        let target3 = vec![legacy_target.clone()];
        let task3 = tokio::spawn(async move {
            attempt(
                &store3,
                &legacy_row,
                "fixture-member",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects3),
                        &store3,
                        &legacy_row,
                        &target3,
                        &|| true,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            ex.json(json!({ "keys": [] }));
        }
        assert_eq!(task3.await.unwrap().unwrap(), None);
        let legacy_deferred = fixture.row(&legacy_key).await;
        let persisted_anchor = legacy_deferred.get_i64("pending_activated_at_ms").unwrap();
        assert!(persisted_anchor >= pre_legacy_ms);
        let legacy_due_ms = legacy_deferred.get_i64("next_attempt_at_ms").unwrap();
        assert!(legacy_due_ms >= persisted_anchor + TEST_QUIESCENCE_MS);
        assert!(fixture
            .store
            .due_in(&legacy_buckets, legacy_due_ms - 1, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());

        let legacy_row2 = loop {
            let server_now = reopened_store.server_time_ms().await.unwrap();
            if server_now >= legacy_due_ms {
                let due = reopened_store
                    .due_in(&legacy_buckets, server_now, CLAIM_LIMIT)
                    .await
                    .unwrap();
                if let [candidate] = due.as_slice() {
                    break candidate.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(
            legacy_row2.mint_quiescence_anchor_ms,
            Some(persisted_anchor)
        );

        let effects4 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store4 = reopened_store.clone();
        let target4 = vec![legacy_target.clone()];
        let task4 = tokio::spawn(async move {
            attempt(
                &store4,
                &legacy_row2,
                "fixture-restarted-member",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects4),
                        &store4,
                        &legacy_row2,
                        &target4,
                        &|| true,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            assert!(reopened_store.server_time_ms().await.unwrap() >= legacy_due_ms);
            ex.json(json!({ "keys": [] }));
        }
        assert!(task4.await.unwrap().unwrap().is_some());
        let legacy_settled = fixture.row(&legacy_key).await;
        assert_eq!(legacy_settled.get_str("status").unwrap(), "settled");
        assert!(legacy_settled.get_document("settlement").is_ok());
        assert_eq!(
            legacy_settled
                .get_document("late_mint_watch")
                .unwrap()
                .get_str("status")
                .unwrap(),
            "active"
        );

        // Part C: Lost claim mid-flight after cutoff MUST retain the debt
        // pending with zero settlement written.
        let lost_sandbox = "fixture-direct-mint-lost-claim";
        let lost_op = "fixture-retire-lost-claim";
        let lost_key = DeterministicKeyTree::new(lost_sandbox, lost_op, 2)
            .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
        let past_anchor = reopened_store.server_time_ms().await.unwrap() - 5_000;
        fixture
            .db
            .collection::<Document>(OUTBOX_DEBTS)
            .insert_one(doc! {
                "_id": &lost_key, "debt_key": &lost_key,
                "kind": CompensationDebtKind::CredentialRevoke.as_str(),
                "resource_kind": "sandbox", "resource_id": lost_sandbox,
                "sandbox_id": lost_sandbox, "owner_id": owner,
                "op_id": lost_op, "op_fence": 2_i64,
                "shard_id": i32::from(sandbox_shard_id(lost_sandbox)),
                "status": "pending", "created_at_ms": past_anchor,
                "pending_activated_at_ms": past_anchor,
                "next_attempt_at_ms": past_anchor, "attempts": 0_i64,
                "payload": {"targets": [&legacy_target_doc]},
            })
            .await
            .unwrap();
        let lost_buckets = [sandbox_shard_id(lost_sandbox)];
        let [lost_row]: [DebtCandidate; 1] = reopened_store
            .due_in(
                &lost_buckets,
                reopened_store.server_time_ms().await.unwrap(),
                CLAIM_LIMIT,
            )
            .await
            .unwrap()
            .try_into()
            .expect("one due lost-claim direct-mint debt");
        let current_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag_for_worker = current_flag.clone();
        let effects5 = CredentialEffects {
            issuer,
            grants: Arc::new(TestGrant),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store5 = reopened_store;
        let target5 = vec![legacy_target];
        let task5 = tokio::spawn(async move {
            let is_current = move || flag_for_worker.load(Ordering::SeqCst);
            attempt(
                &store5,
                &lost_row,
                "fixture-departing-member",
                &is_current,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects5),
                        &store5,
                        &lost_row,
                        &target5,
                        &is_current,
                        test_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        let lost_get = peer.next().await;
        assert_eq!(lost_get.method, Method::GET);
        // Simulate custody loss while the confirming issuer read is in flight.
        current_flag.store(false, Ordering::SeqCst);
        lost_get.json(json!({ "keys": [] }));
        assert_eq!(task5.await.unwrap().unwrap(), None);
        let retained_after_loss = fixture.row(&lost_key).await;
        assert_eq!(retained_after_loss.get_str("status").unwrap(), "pending");
        assert!(retained_after_loss.get("settlement").is_none());

        fixture.db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn d4_direct_mint_late_key_patrol_survives_restart_revokes_late_key_and_preserves_unrelated_keys(
    ) {
        use crate::dependency_test_support::Peer;
        use crate::outbox::credential::{
            deliver_with_schedule, CredentialSettlement, QuiescenceSchedule,
        };
        use crate::outbox::late_mint_patrol::attempt_watch;
        use crate::store::outbox_debts::{
            CredentialTarget, DebtResource, DebtWriter as _, DispatchReservation,
            LateMintWatchCandidate, Op1RollbackAuthority, Origin, PreparedMintIdentity,
        };
        use axum::http::Method;
        use layer2_core::{SandboxId, SubjectId};
        use serde_json::json;
        use std::sync::atomic::AtomicBool;

        struct ToggleGrant(Arc<AtomicBool>);
        #[async_trait::async_trait]
        impl OwnerTokenSource for ToggleGrant {
            async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
                Ok(self
                    .0
                    .load(Ordering::SeqCst)
                    .then(|| SecretValue::new("synthetic-owner-bearer".into())))
            }
        }

        let fixture = Fixture::open().await;
        let mut peer = Peer::start().await;
        let issuer = Arc::new(KeyIssuer::new(
            reqwest::Client::new(),
            &peer.origin,
            "fixture",
        ));
        let grant_available = Arc::new(AtomicBool::new(true));
        let schedule = QuiescenceSchedule {
            quiescence_ms: 1_000,
            watch_initial_delay_ms: 600,
            watch_horizon_ms: 60_000,
        };

        // 1. Old 60s Create guard activated via real DebtWriter (issuing worker
        // disappears before receiving the delayed provider reply).
        let sandbox = "fixture-late-patrol-sandbox";
        let owner = "fixture-owner";
        let op_id = "fixture-create-late-patrol";
        let late_key_id = "fixture-very-late-key";
        let unrelated_key_id = "fixture-unrelated-active-key";
        let digest = "b".repeat(64);
        let origin = Origin {
            resource: DebtResource::Sandbox(SandboxId(sandbox.into())),
            sandbox_id: SandboxId(sandbox.into()),
            owner_id: SubjectId::new(owner),
            op_id: op_id.into(),
            op_fence: 1,
            write_fence: 1,
        };
        let mint_key = DeterministicKeyTree::new(sandbox, op_id, 1).credential_issuance_key();
        let old_create_ms = fixture.store.server_time_ms().await.unwrap() - 60_000;
        fixture.db.create_collection(OUTBOX_DEBTS).await.unwrap();
        let sandboxes = fixture.db.collection::<Document>("sandboxes");
        sandboxes
            .insert_one(doc! {
                "_id": sandbox, "owner": owner, "status": "provisioning", "revision": 1_i64,
                "op_lease": {
                    "op_id": op_id, "op_kind": "provision_sandbox",
                    "phase": "executing", "op_fence": 1_i64,
                },
            })
            .await
            .unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let guard = fixture
            .store
            .put_guard(&mut tx, &origin, &mint_key, old_create_ms)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        assert_eq!(
            fixture
                .store
                .record_mint_dispatch_intent(
                    &mut tx,
                    &guard,
                    &PreparedMintIdentity {
                        provider_identity: issuer.provider_identity(),
                        request_digest: digest.clone(),
                    },
                )
                .await
                .unwrap(),
            DispatchReservation::Reserved
        );
        tx.commit_transaction().await.unwrap();

        let rollback_now_ms = fixture.store.server_time_ms().await.unwrap();
        sandboxes
            .update_one(
                doc! { "_id": sandbox },
                doc! { "$set": {
                    "status": "failed", "owner_slot_released": true,
                    "op_lease.phase": "fencing_rollback",
                } },
            )
            .await
            .unwrap();
        let mut tx = fixture.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        fixture
            .store
            .activate_guard(&mut tx, &guard, &Op1RollbackAuthority::for_test(), rollback_now_ms)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();

        let buckets = [sandbox_shard_id(sandbox)];
        let [row]: [DebtCandidate; 1] = fixture
            .store
            .due_in(
                &buckets,
                fixture.store.server_time_ms().await.unwrap(),
                CLAIM_LIMIT,
            )
            .await
            .unwrap()
            .try_into()
            .expect("one due activated guard debt");
        let DebtPayload::Credentials(targets) = row.payload.clone() else {
            panic!("expected credential payload");
        };

        // 2. Worker 1 attempts pre-quiescence -> defers cleanly.
        let effects1 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store1 = fixture.store.clone();
        let target1 = targets.clone();
        let task1 = tokio::spawn(async move {
            attempt(
                &store1,
                &row,
                "fixture-worker-1",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects1),
                        &store1,
                        &row,
                        &target1,
                        &|| true,
                        schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            ex.json(json!({ "keys": [] }));
        }
        assert_eq!(task1.await.unwrap().unwrap(), None);
        let deferred_due_ms = fixture
            .row(&guard.debt_key)
            .await
            .get_i64("next_attempt_at_ms")
            .unwrap();

        // 3. Wait naturally for quiescence -> confirming GET sees empty ->
        // settles debt (pending_debts == 0) AND atomically persists active late_mint_watch.
        let row2 = loop {
            let server_now = fixture.store.server_time_ms().await.unwrap();
            if server_now >= deferred_due_ms {
                let due = fixture
                    .store
                    .due_in(&buckets, server_now, CLAIM_LIMIT)
                    .await
                    .unwrap();
                if let [candidate] = due.as_slice() {
                    break candidate.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let effects2 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store2 = fixture.store.clone();
        let target2 = targets;
        let task2 = tokio::spawn(async move {
            attempt(
                &store2,
                &row2,
                "fixture-worker-1",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects2),
                        &store2,
                        &row2,
                        &target2,
                        &|| true,
                        schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            ex.json(json!({ "keys": [] }));
        }
        assert!(task2.await.unwrap().unwrap().is_some());
        assert!(fixture
            .store
            .due_in(&buckets, i64::MAX, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());
        let settled_row = fixture.row(&guard.debt_key).await;
        assert_eq!(settled_row.get_str("status").unwrap(), "settled");
        let watch_doc = settled_row.get_document("late_mint_watch").unwrap();
        assert_eq!(watch_doc.get_str("status").unwrap(), "active");
        let first_patrol_due_ms = watch_doc.get_i64("next_patrol_at_ms").unwrap();

        // 4. Stop Worker 1 and reopen store via fresh MongoDB client ("restart 1").
        let client_r1 = Client::with_uri_str(
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required"),
        )
        .await
        .unwrap();
        let store_r1 = OutboxDebtStore::new(&client_r1.database(fixture.db.name()));
        assert!(store_r1
            .due_late_mint_watches_in(&buckets, first_patrol_due_ms - 1, CLAIM_LIMIT)
            .await
            .unwrap()
            .is_empty());

        let wait_due_watch = |store: OutboxDebtStore, due_ms: i64| async move {
            loop {
                let now = store.server_time_ms().await.unwrap();
                if now >= due_ms {
                    let due = store
                        .due_late_mint_watches_in(&buckets, now, CLAIM_LIMIT)
                        .await
                        .unwrap();
                    if let [watch] = due.as_slice() {
                        return watch.clone();
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };

        // 5. Patrol 1 on restarted worker: grant unavailable -> watch retained active
        // with observable last_error="reauthorization_required" and rescheduled.
        let watch1: LateMintWatchCandidate =
            wait_due_watch(store_r1.clone(), first_patrol_due_ms).await;
        grant_available.store(false, Ordering::SeqCst);
        let effects_p1 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        assert_eq!(
            attempt_watch(
                &store_r1,
                &effects_p1,
                &watch1,
                "fixture-restarted-patrol-1",
                &|| true,
                now_ms,
                Some(500),
            )
            .await
            .unwrap(),
            Some(WriteDisposition::Applied(OutboxStatus::Pending))
        );
        let after_grant_miss = fixture.row(&guard.debt_key).await;
        let w_grant = after_grant_miss.get_document("late_mint_watch").unwrap();
        assert_eq!(w_grant.get_str("status").unwrap(), "active");
        assert_eq!(w_grant.get_i64("attempts").unwrap(), 1);
        assert_eq!(
            w_grant.get_str("last_error").unwrap(),
            "reauthorization_required"
        );
        let patrol2_due_ms = w_grant.get_i64("next_patrol_at_ms").unwrap();

        // 6. Patrol 2: grant restored, provider answers 503 -> watch retained active
        // with last_error="unavailable" and rescheduled.
        grant_available.store(true, Ordering::SeqCst);
        let watch2 = wait_due_watch(store_r1.clone(), patrol2_due_ms).await;
        let effects_p2 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store_p2 = store_r1.clone();
        let task_p2 = tokio::spawn(async move {
            attempt_watch(
                &store_p2,
                &effects_p2,
                &watch2,
                "fixture-restarted-patrol-1",
                &|| true,
                now_ms,
                Some(500),
            )
            .await
        });
        let err_get = peer.next().await;
        assert_eq!(err_get.method, Method::GET);
        err_get.respond(503, "");
        assert_eq!(
            task_p2.await.unwrap().unwrap(),
            Some(WriteDisposition::Applied(OutboxStatus::Pending))
        );
        let after_503 = fixture.row(&guard.debt_key).await;
        let w_503 = after_503.get_document("late_mint_watch").unwrap();
        assert_eq!(w_503.get_str("status").unwrap(), "active");
        assert_eq!(w_503.get_i64("attempts").unwrap(), 2);
        assert_eq!(w_503.get_str("last_error").unwrap(), "unavailable");
        let patrol3_due_ms = w_503.get_i64("next_patrol_at_ms").unwrap();

        // 7. Restart AGAIN on a 3rd fresh MongoDB client ("fixture-patrol-survivor").
        // Late key FIRST appears AFTER settlement & restarts, alongside an unrelated active key!
        drop(store_r1);
        let client_r2 = Client::with_uri_str(
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required"),
        )
        .await
        .unwrap();
        let store_r2 = OutboxDebtStore::new(&client_r2.database(fixture.db.name()));
        let watch3 = wait_due_watch(store_r2.clone(), patrol3_due_ms).await;
        let effects_p3 = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store_p3 = store_r2.clone();
        let task_p3 = tokio::spawn(async move {
            attempt_watch(
                &store_p3,
                &effects_p3,
                &watch3,
                "fixture-patrol-survivor",
                &|| true,
                now_ms,
                Some(500),
            )
            .await
        });
        let unrelated_json = json!({
            "id": unrelated_key_id,
            "name": "cma:fixture:unrelated-mint-other-sandbox",
            "is_active": true,
        });
        let late_json = json!({
            "id": late_key_id,
            "name": format!("cma:fixture:{}", mint_key.as_str()),
            "is_active": true,
        });
        // Initial inventory read returns BOTH the late key and the unrelated active key.
        let list_initial = peer.next().await;
        assert_eq!(list_initial.method, Method::GET);
        list_initial.json(json!({ "keys": [&late_json, &unrelated_json] }));
        // Patrol MUST revoke ONLY the late key.
        let del_late = peer.next().await;
        assert_eq!(del_late.method, Method::DELETE);
        assert_eq!(
            del_late.uri.path(),
            format!("/api/v1/api-keys/{late_key_id}")
        );
        del_late.respond(204, "");
        // Confirmation 1 (operation-named absence) & Confirmation 2 (exact-key-ID absence)
        // both still show the preserved unrelated active key.
        for _ in 0..2 {
            let confirm = peer.next().await;
            assert_eq!(confirm.method, Method::GET);
            confirm.json(json!({ "keys": [&unrelated_json] }));
        }
        assert_eq!(
            task_p3.await.unwrap().unwrap(),
            Some(WriteDisposition::Applied(OutboxStatus::Settled))
        );
        let revoked_row = fixture.row(&guard.debt_key).await;
        let w_revoked = revoked_row.get_document("late_mint_watch").unwrap();
        assert_eq!(w_revoked.get_str("status").unwrap(), "revoked");
        assert!(w_revoked.get("claim").is_none());
        assert!(w_revoked.get("last_error").is_none());
        assert_eq!(
            w_revoked.get_array("revoked_keys").unwrap(),
            &[mongodb::bson::Bson::String(late_key_id.into())]
        );
        assert_eq!(
            peer.count_route("DELETE", &format!("/api/v1/api-keys/{late_key_id}")),
            1
        );
        assert_eq!(
            peer.count_route("DELETE", &format!("/api/v1/api-keys/{unrelated_key_id}")),
            0
        );

        // 8. Horizon exhaustion: empty read started AT OR AFTER expires_at_ms marks exhausted.
        let exp_sandbox = "fixture-late-patrol-exhaust";
        let exp_op = "fixture-retire-exhaust";
        let exp_mint = "mint_00000000-0000-4000-8000-000000000097";
        let exp_key = DeterministicKeyTree::new(exp_sandbox, exp_op, 2)
            .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
        let exp_target = CredentialTarget::Mint {
            mint_op_id: exp_mint.into(),
            provider_identity: issuer.provider_identity(),
            request_digest: digest,
        };
        let exp_target_doc = mongodb::bson::serialize_to_document(&exp_target).unwrap();
        let past_anchor = store_r2.server_time_ms().await.unwrap() - 5_000;
        fixture
            .db
            .collection::<Document>(OUTBOX_DEBTS)
            .insert_one(doc! {
                "_id": &exp_key, "debt_key": &exp_key,
                "kind": CompensationDebtKind::CredentialRevoke.as_str(),
                "resource_kind": "sandbox", "resource_id": exp_sandbox,
                "sandbox_id": exp_sandbox, "owner_id": owner,
                "op_id": exp_op, "op_fence": 2_i64,
                "shard_id": i32::from(sandbox_shard_id(exp_sandbox)),
                "status": "pending", "created_at_ms": past_anchor,
                "pending_activated_at_ms": past_anchor,
                "next_attempt_at_ms": past_anchor, "attempts": 0_i64,
                "payload": {"targets": [&exp_target_doc]},
            })
            .await
            .unwrap();
        let exp_buckets = [sandbox_shard_id(exp_sandbox)];
        let [exp_row]: [DebtCandidate; 1] = store_r2
            .due_in(
                &exp_buckets,
                store_r2.server_time_ms().await.unwrap(),
                CLAIM_LIMIT,
            )
            .await
            .unwrap()
            .try_into()
            .expect("one due exhaust row");
        let short_schedule = QuiescenceSchedule {
            quiescence_ms: 1_000,
            watch_initial_delay_ms: 400,
            watch_horizon_ms: 600,
        };
        let effects_exp = CredentialEffects {
            issuer: issuer.clone(),
            grants: Arc::new(ToggleGrant(grant_available.clone())),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store_exp = store_r2.clone();
        let target_exp = vec![exp_target];
        let task_exp = tokio::spawn(async move {
            attempt(
                &store_exp,
                &exp_row,
                "fixture-patrol-survivor",
                &|| true,
                |_| async {
                    deliver_with_schedule(
                        Some(&effects_exp),
                        &store_exp,
                        &exp_row,
                        &target_exp,
                        &|| true,
                        short_schedule,
                    )
                    .await
                    .map_err(credential_effect_failure)
                },
                now_ms,
            )
            .await
        });
        for _ in 0..2 {
            let ex = peer.next().await;
            assert_eq!(ex.method, Method::GET);
            ex.json(json!({ "keys": [] }));
        }
        assert!(task_exp.await.unwrap().unwrap().is_some());
        let exp_watch_doc = fixture
            .row(&exp_key)
            .await
            .get_document("late_mint_watch")
            .unwrap()
            .clone();
        let expires_at_ms = exp_watch_doc.get_i64("expires_at_ms").unwrap();
        // Wait naturally past expires_at_ms so confirming empty read begins at or after horizon.
        let exp_watch = loop {
            let now = store_r2.server_time_ms().await.unwrap();
            if now >= expires_at_ms {
                let due = store_r2
                    .due_late_mint_watches_in(&exp_buckets, now, CLAIM_LIMIT)
                    .await
                    .unwrap();
                if let [watch] = due.as_slice() {
                    break watch.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let effects_exp2 = CredentialEffects {
            issuer,
            grants: Arc::new(ToggleGrant(grant_available)),
            exact_keys: None,
            settlement: CredentialSettlement::DirectRevocation,
            reauthorization_recovery: false,
        };
        let store_exp2 = store_r2.clone();
        let task_exp2 = tokio::spawn(async move {
            attempt_watch(
                &store_exp2,
                &effects_exp2,
                &exp_watch,
                "fixture-patrol-survivor",
                &|| true,
                now_ms,
                Some(200),
            )
            .await
        });
        let final_get = peer.next().await;
        assert_eq!(final_get.method, Method::GET);
        assert!(store_r2.server_time_ms().await.unwrap() >= expires_at_ms);
        final_get.json(json!({ "keys": [] }));
        assert_eq!(
            task_exp2.await.unwrap().unwrap(),
            Some(WriteDisposition::Applied(OutboxStatus::Settled))
        );
        let exhausted = fixture.row(&exp_key).await;
        assert_eq!(
            exhausted
                .get_document("late_mint_watch")
                .unwrap()
                .get_str("status")
                .unwrap(),
            "exhausted"
        );

        fixture.db.drop().await.unwrap();
    }

    mod watch_tests;
}
