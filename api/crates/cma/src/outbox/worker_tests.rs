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

impl OutboxDependencies {
    /// Claim and attempt one already discovered candidate exactly as the
    /// worker does after discovery.
    pub(crate) async fn attempt_discovered(
        &self,
        row: &DebtCandidate,
    ) -> Result<Option<Duration>, WriterError> {
        let current = || true;
        attempt(
            &self.store,
            row,
            "fixture-member",
            &current,
            async |claim| dispatch(self, row, claim, &current).await,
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

mod mongo_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
    use layer2_core::{sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree};
    use mongodb::{
        bson::{doc, Document},
        Client, Database,
    };

    use super::*;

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
                    async |_| {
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
            async |_| Err(Failure::Permanent(AttemptError::AuthorityMismatch)),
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
            async |_| {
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
            async |claim| {
                assert!(claim.revision > old.revision);
                assert_eq!(claim.member, "successor-member");
                Ok(AttemptResult::Settled {
                    evidence_id: "fixture-successor".into(),
                })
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
}
