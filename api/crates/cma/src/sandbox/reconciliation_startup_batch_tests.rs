use super::run;
use std::{cell::RefCell, rc::Rc, time::Duration};
use tokio::sync::oneshot;

#[tokio::test]
async fn shutdown_joins_started_bindings_without_admitting_more() {
    let stopping = std::cell::Cell::new(false);
    let started = std::cell::Cell::new(0);
    let (senders, receivers): (Vec<_>, Vec<_>) = (0..4).map(|_| oneshot::channel()).unzip();
    let batch = run(
        receivers,
        2,
        || stopping.get(),
        |receive| async {
            started.set(started.get() + 1);
            Ok::<_, ()>(receive.await.unwrap())
        },
    );
    tokio::pin!(batch);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.get(), 2);
    stopping.set(true);
    let mut senders = senders.into_iter();
    senders.next().unwrap().send(true).unwrap();
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.get(), 2);
    senders.next().unwrap().send(false).unwrap();
    let report = batch.await;
    assert_eq!((report.started, report.settled, report.deferred), (2, 2, 1));
    assert!(report.error.is_none());
}

#[tokio::test(start_paused = true)]
async fn thirty_four_bindings_overlap_at_eight_and_keep_each_chain_in_order() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let counts = Rc::new(RefCell::new((0usize, 0usize)));
    let started = tokio::time::Instant::now();
    let report = run(
        0..34,
        8,
        || false,
        |id| {
            let events = events.clone();
            let counts = counts.clone();
            async move {
                {
                    let mut counts = counts.borrow_mut();
                    counts.0 += 1;
                    counts.1 = counts.1.max(counts.0);
                }
                for phase in ["proof", "status", "cas"] {
                    events.borrow_mut().push((id, phase));
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                counts.borrow_mut().0 -= 1;
                Ok::<_, ()>(id != 7)
            }
        },
    )
    .await;
    assert_eq!(
        (report.started, report.settled, report.deferred),
        (34, 34, 1)
    );
    assert_eq!(report.peak, 8);
    assert_eq!(report.settled_prefix, 7);
    assert_eq!(*counts.borrow(), (0, 8));
    assert!(report.error.is_none());
    assert_eq!(started.elapsed(), Duration::from_secs(15));
    for id in 0..34 {
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter_map(|(found, phase)| (*found == id).then_some(*phase))
                .collect::<Vec<_>>(),
            ["proof", "status", "cas"]
        );
    }
}

struct Completion {
    done: bool,
    cancelled: Rc<RefCell<usize>>,
}
impl Drop for Completion {
    fn drop(&mut self) {
        if !self.done {
            *self.cancelled.borrow_mut() += 1;
        }
    }
}

#[tokio::test]
async fn observed_error_closes_admission_and_drains_held_siblings_before_return() {
    let started = Rc::new(RefCell::new(Vec::new()));
    let cancelled = Rc::new(RefCell::new(0));
    let (mut senders, receivers): (Vec<_>, Vec<_>) = (0..12)
        .map(|_| {
            let (send, receive) = oneshot::channel::<Result<bool, &'static str>>();
            (Some(send), receive)
        })
        .unzip();
    let batch = run(
        receivers.into_iter().enumerate(),
        8,
        || false,
        |(id, receive)| {
            let started = started.clone();
            let cancelled = cancelled.clone();
            async move {
                let mut completion = Completion {
                    done: false,
                    cancelled,
                };
                started.borrow_mut().push(id);
                let result = receive.await.unwrap();
                completion.done = true;
                result
            }
        },
    );
    tokio::pin!(batch);
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    senders[2]
        .take()
        .unwrap()
        .send(Err("first observed"))
        .unwrap();
    // Poll until the injected error is observed while every sibling is held.
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    senders[0].take().unwrap().send(Ok(false)).unwrap();
    assert!(futures_util::poll!(&mut batch).is_pending());
    assert_eq!(started.borrow().len(), 8);
    for sender in senders.iter_mut().take(8).filter_map(Option::take) {
        sender.send(Err("later error")).unwrap();
    }
    let report = batch.await;
    assert_eq!(report.error, Some("first observed"));
    assert_eq!((report.started, report.settled, report.deferred), (8, 8, 1));
    assert_eq!(*cancelled.borrow(), 0);
    assert_eq!(started.borrow().len(), 8);
}

#[tokio::test]
async fn serial_fallback_preserves_row_order_and_first_error_boundary() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let report = run(
        0..5,
        1,
        || false,
        |id| {
            let events = events.clone();
            async move {
                events.borrow_mut().push((id, "start"));
                tokio::task::yield_now().await;
                events.borrow_mut().push((id, "finish"));
                if id == 2 {
                    Err("stop")
                } else {
                    Ok(id != 0)
                }
            }
        },
    )
    .await;
    assert_eq!(report.error, Some("stop"));
    assert_eq!(report.peak, 1);
    assert_eq!((report.started, report.settled, report.deferred), (3, 3, 1));
    assert_eq!(
        *events.borrow(),
        [
            (0, "start"),
            (0, "finish"),
            (1, "start"),
            (1, "finish"),
            (2, "start"),
            (2, "finish")
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn slow_discovery_preserves_admission_and_revalidates_scope() {
    use super::super::{BindingObservation, Publication, SandboxReconciler, ScopedBindingStore};
    use super::super::{StartupPage, WorkScope, PAGE_ADMISSION};
    use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
    use crate::store::sandbox_admission_mongo_integration_tests::sandbox;
    use layer2_core::sandbox::{
        lifecycle::ActiveOpLease,
        store::{InMemorySandboxStore, Page, PageRequest},
        Sandbox, SandboxPolicy, SandboxStoreError,
    };
    use layer2_core::SandboxId;
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use std::sync::Arc;
    use tokio::time::{sleep, Instant};

    struct NoBinding;

    #[async_trait::async_trait]
    impl ScopedBindingStore for NoBinding {
        async fn observed_lease(
            &self,
            _: &WorkScope<'_>,
            _: &Sandbox,
        ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
            panic!("the fixture row has no binding");
        }

        async fn publish_binding(
            &self,
            _: &WorkScope<'_>,
            _: BindingObservation<'_>,
        ) -> Result<Publication, SandboxStoreError> {
            panic!("the fixture row has no binding");
        }

        fn wake_sandbox(&self, _: &SandboxId) {
            panic!("the fixture row has no binding");
        }
    }

    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let reconciler = SandboxReconciler::new(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(adapter),
        Arc::new(SandboxPolicy::default()),
        "fixture".into(),
    );
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let request = PageRequest::new(1, Some("sbx_previous".into())).unwrap();
    let row = sandbox("sbx_successor", "fixture-launch");
    let discover = || async {
        sleep(PAGE_ADMISSION + Duration::from_secs(1)).await;
        Ok(Page {
            items: vec![row.clone()],
            next: Some(row.id.to_string()),
        })
    };
    let stable = reconciler
        .settle_discovered_binding_page(&scope, &request, discover(), &NoBinding, &|| true)
        .await
        .unwrap();
    let StartupPage::Settled { next: Some(next) } = stable else {
        panic!("slow discovery must leave a full admission window");
    };
    assert_eq!(next.after, row.id.as_str());
    assert_eq!(next.placement_revision, scope.placement_revision);

    let expires_at = Instant::now() + PAGE_ADMISSION;
    let expired = reconciler
        .settle_discovered_binding_page(&scope, &request, discover(), &NoBinding, &|| {
            Instant::now() < expires_at
        })
        .await
        .unwrap();
    assert!(matches!(expired, StartupPage::AuthorityLost));
    assert_eq!(request.cursor.as_deref(), Some("sbx_previous"));
}

#[cfg(test)]
pub(in crate::sandbox::reconciliation::startup) mod mongo_fixture {
    use super::super::super::{
        BindingObservation, Publication, SandboxReconciler, ScopedBindingStore, WorkScope,
    };
    use super::super::super::{StartupPage, BINDING_CONCURRENCY, PAGE_SIZE};
    use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
    use crate::sandbox::reconciliation::authority::StartupCheckpoint;
    use crate::shutdown::ShutdownCoordinator;
    use crate::store::{
        agent_ownership::MongoAgentOwnership,
        sandbox_maintenance::mongo_integration_tests::{database, fixture},
        MongoSandboxStore,
    };
    use layer2_core::sandbox::{Sandbox, SandboxStoreError};
    use layer2_core::{
        agent_ownership::{
            ConfirmedMembership, Member, MembershipUpdate, OwnershipStore, PROTOCOL_VERSION,
        },
        sandbox::{lifecycle::ActiveOpLease, store::SandboxStore, SandboxPolicy},
        sandbox_shard_id, SandboxId,
    };
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use mongodb::bson::{doc, Document};
    use std::sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    };
    use std::time::Duration;
    use tokio::{sync::Semaphore, time::Instant};

    struct Control {
        store: MongoSandboxStore,
        entered: Semaphore,
        release: Semaphore,
        attempts: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ScopedBindingStore for Control {
        async fn observed_lease(
            &self,
            _: &WorkScope<'_>,
            sandbox: &Sandbox,
        ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
            assert_eq!(
                self.store.get_sandbox(&sandbox.id).await?,
                Some(sandbox.clone())
            );
            self.attempts.fetch_add(1, SeqCst);
            self.entered.add_permits(1);
            self.release.acquire().await.unwrap().forget();
            Ok(None)
        }

        async fn publish_binding(
            &self,
            _: &WorkScope<'_>,
            _: BindingObservation<'_>,
        ) -> Result<Publication, SandboxStoreError> {
            panic!("this fixture has no provider binding to publish");
        }

        fn wake_sandbox(&self, _: &SandboxId) {
            panic!("an unconfirmed binding must not wake B1");
        }
    }

    async fn publish(router: &ShardRouter, store: &MongoAgentOwnership, generation: u64) {
        let now = Instant::now();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: generation,
                    routing_generation: generation,
                    membership: store.membership().await.unwrap(),
                    sample_started_at: now,
                    valid_until: now + Duration::from_secs(12),
                }),
                now,
            )
            .unwrap();
    }

    pub(in crate::sandbox::reconciliation::startup) async fn exercise_startup_page(stopping: bool) {
        let page_size = usize::from(PAGE_SIZE);
        let (client, name, store) = database().await;
        let db = client.database(&name);
        let sandboxes = db.collection::<Document>("sandboxes");
        for index in 0..PAGE_SIZE + 2 {
            let (row, _) = fixture(&store, &format!("sbx_page_{index:03}")).await;
            sandboxes
                .update_one(
                    doc! { "_id": row.id.as_str() },
                    doc! { "$set": { "shard_id": i32::from(sandbox_shard_id(row.id.as_str())) } },
                )
                .await
                .unwrap();
        }

        let members = MongoAgentOwnership::open(&client, &name).await.unwrap();
        let instance_id = "fixture-manager";
        members
            .register(Member {
                instance_id: instance_id.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 16,
            })
            .await
            .unwrap();
        let (router, routing) = DispatchRouting::standalone(instance_id.into());
        assert!(routing.snapshot(Instant::now()).is_none());
        let control = Control {
            store: store.clone(),
            entered: Semaphore::new(0),
            release: Semaphore::new(if stopping { 0 } else { page_size + 2 }),
            attempts: AtomicUsize::new(0),
        };
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let reconciler = SandboxReconciler::new(
            Arc::new(store),
            Arc::new(adapter),
            Arc::new(SandboxPolicy::default()),
            "fixture".into(),
        );
        let shutdown = ShutdownCoordinator::new();
        let signal = shutdown.subscribe();
        let checkpoints = db.collection("cma_agent_manager_members");
        assert!(matches!(
            reconciler
                .advance_startup_recovery(&routing, &control, &checkpoints, &signal)
                .await
                .unwrap(),
            StartupPage::AuthorityLost
        ));
        assert_eq!(control.attempts.load(SeqCst), 0);
        publish(&router, &members, 1).await;
        let view = routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let page = reconciler.advance_startup_recovery(&routing, &control, &checkpoints, &signal);
        let result = if stopping {
            tokio::pin!(page);
            tokio::select! {
                permits = control.entered.acquire_many(BINDING_CONCURRENCY as u32) => {
                    permits.unwrap().forget();
                }
                result = &mut page => panic!("page finished before shutdown: {}", result.is_ok()),
                () = tokio::time::sleep(Duration::from_secs(3)) => panic!("binding admission did not reach the concurrency limit"),
            }
            shutdown.signal();
            assert!(futures_util::poll!(&mut page).is_pending());
            control.release.add_permits(BINDING_CONCURRENCY);
            assert_eq!(control.attempts.load(SeqCst), BINDING_CONCURRENCY);
            page.await.unwrap()
        } else {
            page.await.unwrap()
        };
        if stopping {
            assert!(matches!(result, StartupPage::AuthorityLost));
            assert_eq!(control.attempts.load(SeqCst), BINDING_CONCURRENCY);
            assert!(matches!(
                StartupCheckpoint::load(&checkpoints, &scope).await.unwrap(),
                StartupCheckpoint::Beginning
            ));
            assert_eq!(
                sandboxes
                    .count_documents(doc! {"record.runtime.boot_id": {"$exists": true}})
                    .await
                    .unwrap(),
                0
            );
        } else {
            let StartupPage::Settled { next: Some(cursor) } = result else {
                panic!("expected bounded discovery to return its next cursor");
            };
            assert_eq!(control.attempts.load(SeqCst), page_size);
            let StartupCheckpoint::After(resumed) =
                StartupCheckpoint::load(&checkpoints, &scope).await.unwrap()
            else {
                panic!("expected Mongo to retain the settled page cursor");
            };
            assert_eq!(cursor, resumed);
            // Let the 30 s binding backoff and the old placement expire while
            // keeping the member and the MongoDB driver's monitor alive.
            for _ in 0..10 {
                tokio::time::sleep(Duration::from_secs(3)).await;
                members.heartbeat(instance_id, false).await.unwrap();
            }
            assert!(routing.snapshot(Instant::now()).is_none());
            publish(&router, &members, 2).await;
            let view = routing.snapshot(Instant::now()).unwrap();
            let replacement = view.work_scope().unwrap();
            assert_ne!(replacement.placement_revision, cursor.placement_revision);
            assert!(matches!(
                StartupCheckpoint::load(&checkpoints, &replacement)
                    .await
                    .unwrap(),
                StartupCheckpoint::Beginning
            ));
            assert!(matches!(
                reconciler
                    .recover_binding_page(&routing, &replacement, Some(&cursor), &control, &signal)
                    .await
                    .unwrap(),
                StartupPage::AuthorityLost
            ));
            assert_eq!(control.attempts.load(SeqCst), page_size);
            control.release.add_permits(page_size);
            let restarted = reconciler
                .advance_startup_recovery(&routing, &control, &checkpoints, &signal)
                .await
                .unwrap();
            assert!(
                matches!(restarted, StartupPage::Settled { next: Some(next) }
                if next.placement_revision == replacement.placement_revision && next.after == cursor.after)
            );
            assert_eq!(control.attempts.load(SeqCst), 2 * page_size);
            let tail = reconciler
                .advance_startup_recovery(&routing, &control, &checkpoints, &signal)
                .await
                .unwrap();
            assert!(matches!(tail, StartupPage::Settled { next: None }));
            assert_eq!(control.attempts.load(SeqCst), 2 * page_size + 2);
            assert!(matches!(
                StartupCheckpoint::load(&checkpoints, &replacement)
                    .await
                    .unwrap(),
                StartupCheckpoint::Complete
            ));
        }
        db.drop().await.unwrap();
    }
}
