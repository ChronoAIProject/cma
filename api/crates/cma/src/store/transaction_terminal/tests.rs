//! A transaction whose commit or abort is cancelled mid-send must not keep its
//! row locks (#3288).
use super::GuardedTerminal as _;
use crate::store::agent_ownership::admission::MemberPermit;
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client, ClientSession, Collection,
};
use std::time::{Duration, Instant};

#[tokio::test]
async fn a_stopped_read_only_terminal_command_joins_its_cleanup() {
    use tokio::sync::{oneshot, watch};

    struct CleanupOnCancel(Option<oneshot::Receiver<()>>);
    impl Drop for CleanupOnCancel {
        fn drop(&mut self) {
            let release = self.0.take().unwrap();
            super::track_cleanup(tokio::spawn(async { release.await.unwrap() }));
        }
    }

    let (stop, shutdown) = watch::channel(false);
    let (started, active) = oneshot::channel();
    let (release, cleanup) = oneshot::channel();
    let worker = tokio::spawn(async move {
        crate::store::contention::finish_discovery(Some(&shutdown), async {
            let _cleanup = CleanupOnCancel(Some(cleanup));
            started.send(()).unwrap();
            std::future::pending::<()>().await;
        })
        .await
    });
    active.await.unwrap();
    stop.send_replace(true);
    tokio::task::yield_now().await;
    assert!(!worker.is_finished());
    release.send(()).unwrap();
    assert_eq!(worker.await.unwrap(), None);
}

#[tokio::test]
async fn quarantined_session_emits_single_kill_releases_permit_and_withholds_lsid() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    // Accept and hold connections locally so `kill_session` stays genuinely in
    // flight until `server_selection_timeout` expires.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let acceptor = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });

    let uri = format!("mongodb://{addr}/?directConnection=true");
    // Exercise both member-admitted (startup rollback) and unadmitted (access-tool) paths.
    for with_permit in [true, false] {
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.server_selection_timeout = Some(Duration::from_millis(250));

        let capacity = Arc::new(super::QuarantineCapacity::with_limits(
            2,
            Duration::from_secs(10),
            options,
        ));
        let cleanups = Arc::new(Mutex::new(Vec::new()));
        let admission_gate = Arc::new(MemberAdmission::new("member-quarantine".into()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let slot = capacity.try_reserve().expect("quarantine cleanup slot");
        let epoch = capacity.checkout_client().unwrap();
        let initial_epoch = epoch.epoch();
        let raw_session = epoch.client().start_session().await.unwrap();
        let timed_out_lsid = raw_session.id().clone();
        let mut unrelated = epoch.client().start_session().await.unwrap();

        let (raw_session, admission) = if with_permit {
            let permit = admission_gate
                .admit_member("member-quarantine", deadline, "startup_purge_reserve")
                .await
                .unwrap();
            let guard = super::GuardedSession::from(raw_session);
            let admission = super::AdmittedTransaction::new(permit, &guard);
            (guard.disarm(), Some(admission))
        } else {
            (raw_session, None)
        };
        let permit_probe =
            admission_gate.admit_member("member-quarantine", deadline, "start_agent");
        tokio::pin!(permit_probe);
        if with_permit {
            assert!(
                futures_util::poll!(&mut permit_probe).is_pending(),
                "member permit must be held before timeout quarantine"
            );
        }

        let (mut session, quarantine) =
            super::QuarantinedSession::with_admission(raw_session, epoch, slot, admission);
        let sibling_lsid = super::TERMINAL_CLEANUP
            .scope(cleanups.clone(), async {
                quarantine
                    .run(async {
                        session.arm();
                        // Dropping an inner per-command guard (commit_guarded /
                        // abort_guarded) inside QuarantineScope must not schedule a
                        // duplicate kill for the quarantined session.
                        let inner_guard = super::TerminalSession::borrow(session.as_mut()).await.unwrap();
                        assert!(
                            inner_guard.spare().is_none(),
                            "inner cancellation must defer to the owning QuarantineScope"
                        );
                        drop(inner_guard);
                        assert_eq!(cleanups.lock().unwrap().len(), 0);

                        // A distinct session in the same task remains guarded normally.
                        let other_guard = super::TerminalSession::borrow(&mut unrelated).await.unwrap();
                        assert!(other_guard.spare().is_some());
                        other_guard.disarm();

                        // Timeout path: quarantine spawns one kill holding the owned
                        // ClientSession and releases caller permits immediately.
                        session.quarantine();
                        assert_eq!(
                            cleanups.lock().unwrap().len(),
                            1,
                            "timeout must schedule strictly one cleanup task"
                        );
                        if with_permit {
                            let next =
                                tokio::time::timeout(Duration::from_millis(50), &mut permit_probe)
                                    .await
                                    .expect(
                                        "member permit must be released immediately on quarantine",
                                    )
                                    .expect("queued sibling acquires member permit");
                            drop(next);
                        }
                        tokio::task::yield_now().await;
                        // An immediate sibling operation cannot check out the
                        // quarantined session's lsid while killSessions is in flight.
                        let sibling_epoch = capacity.checkout_client().unwrap();
                        let sibling = sibling_epoch.client().start_session().await.unwrap();
                        let id = sibling.id().clone();
                        assert_ne!(
                            id, timed_out_lsid,
                            "quarantined ClientSession must not return to the pool while killSessions is in flight"
                        );
                        id
                    })
                    .await
            })
            .await;
        drop(session);
        drop(unrelated);

        let tasks = std::mem::take(&mut *cleanups.lock().unwrap());
        assert_eq!(
            tasks.len(),
            1,
            "dropping QuarantinedSession after quarantine must not schedule a second kill"
        );
        assert_ne!(sibling_lsid, timed_out_lsid);
        for task in tasks {
            task.await.unwrap();
        }
        // Unreachable local listener fails killSessions (ambiguous outcome), so
        // the whole isolated client epoch is retired and replaced while capacity
        // is reclaimed immediately without waiting on any TTL.
        assert_eq!(capacity.active_cleanup_tasks(), 0);
        assert_eq!(capacity.retained_sessions(), 0);
        assert_eq!(capacity.available_slots(), 2);
        assert_eq!(capacity.epoch_rotations(), 1);
        assert_eq!(capacity.current_epoch(), Some(initial_epoch + 1));
        assert_eq!(capacity.retired_clients(), 1);
        tokio::time::sleep(Duration::from_millis(20)).await;
        let next_epoch = capacity.checkout_client().unwrap();
        assert_eq!(next_epoch.epoch(), initial_epoch + 1);
        let after = next_epoch.client().start_session().await.unwrap();
        assert_ne!(after.id(), &timed_out_lsid);
        drop(after);
    }

    acceptor.abort();
}

#[tokio::test]
async fn quarantined_session_outer_cancellation_emits_single_kill_and_retains_permit() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let acceptor = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });

    let uri = format!("mongodb://{addr}/?directConnection=true");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(250));

    let capacity = Arc::new(super::QuarantineCapacity::with_limits(
        2,
        Duration::from_secs(10),
        options,
    ));
    let cleanups = Arc::new(Mutex::new(Vec::new()));
    let admission_gate = Arc::new(MemberAdmission::new("member-cancel".into()));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let slot = capacity.try_reserve().expect("quarantine cleanup slot");
    let epoch = capacity.checkout_client().unwrap();
    let initial_epoch = epoch.epoch();
    let raw_session = epoch.client().start_session().await.unwrap();
    let cancelled_lsid = raw_session.id().clone();
    let permit = admission_gate
        .admit_member("member-cancel", deadline, "startup_publish_failed")
        .await
        .unwrap();
    let guard = super::GuardedSession::from(raw_session);
    let admission = super::AdmittedTransaction::new(permit, &guard);
    let raw_session = guard.disarm();

    super::TERMINAL_CLEANUP
        .scope(cleanups.clone(), async {
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let mut attempt = Box::pin(async move {
                let (mut session, quarantine) = super::QuarantinedSession::with_admission(
                    raw_session,
                    epoch,
                    slot,
                    Some(admission),
                );
                quarantine
                    .run(async {
                        session.arm();
                        // Simulate being cancelled mid-commit_guarded with an inner guard.
                        let _inner = super::TerminalSession::borrow(session.as_mut())
                            .await
                            .unwrap();
                        let _ = entered_tx.send(());
                        std::future::pending::<()>().await;
                    })
                    .await;
            });
            assert!(futures_util::poll!(&mut attempt).is_pending());
            entered_rx.await.unwrap();
            drop(attempt);
        })
        .await;

    let tasks = std::mem::take(&mut *cleanups.lock().unwrap());
    assert_eq!(
        tasks.len(),
        1,
        "outer cancellation must schedule strictly one cleanup task"
    );
    tokio::task::yield_now().await;
    let sibling_epoch = capacity.checkout_client().unwrap();
    let sibling = sibling_epoch.client().start_session().await.unwrap();
    assert_ne!(
        sibling.id(),
        &cancelled_lsid,
        "cancelled ClientSession must stay quarantined while killSessions is in flight"
    );
    let blocked_permit = admission_gate.admit_member("member-cancel", deadline, "start_agent");
    tokio::pin!(blocked_permit);
    assert!(
        futures_util::poll!(&mut blocked_permit).is_pending(),
        "outer cancellation must retain MemberPermit until killSessions settles"
    );
    for task in tasks {
        task.await.unwrap();
    }
    let acquired = tokio::time::timeout(Duration::from_millis(50), &mut blocked_permit)
        .await
        .expect("MemberPermit must be released once killSessions settles")
        .expect("waiter acquires permit after cleanup");
    drop(acquired);
    // Sibling still held an Arc to `initial_epoch`; once it drops, the retired
    // client enqueues for shutdown cleanly.
    drop(sibling);
    drop(sibling_epoch);
    assert_eq!(capacity.active_cleanup_tasks(), 0);
    assert_eq!(capacity.retained_sessions(), 0);
    assert_eq!(capacity.available_slots(), 2);
    assert_eq!(capacity.epoch_rotations(), 1);
    assert_eq!(capacity.current_epoch(), Some(initial_epoch + 1));
    assert_eq!(capacity.retired_clients(), 1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let next_epoch = capacity.checkout_client().unwrap();
    assert_eq!(next_epoch.epoch(), initial_epoch + 1);
    let after = next_epoch.client().start_session().await.unwrap();
    assert_ne!(after.id(), &cancelled_lsid);
    drop(after);
    acceptor.abort();
}

#[tokio::test]
async fn delayed_kill_beyond_cleanup_timeout_rotates_isolated_client_for_sibling() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::sync::Notify;

    // Control: a definitive safe killSessions outcome frees the slot without
    // rotating the isolated client and returns the session to its pool.
    let ok_capacity = Arc::new(super::QuarantineCapacity::with_limits(
        2,
        Duration::from_millis(200),
        super::kill_fixture::options(|| async {
            doc! {"ok": 1}
        })
        .await,
    ));
    let ok_slot = ok_capacity.try_reserve().unwrap();
    let ok_epoch = ok_capacity.checkout_client().unwrap();
    let ok_raw = ok_epoch.client().start_session().await.unwrap();
    let ok_lsid = ok_raw.id().clone();
    super::join_cleanup(async {
        let (mut session, scope) = super::QuarantinedSession::new(ok_raw, ok_epoch, ok_slot);
        scope
            .run(async {
                session.arm();
                session.quarantine();
            })
            .await;
    })
    .await;
    assert_eq!(ok_capacity.retained_sessions(), 0);
    assert_eq!(ok_capacity.active_cleanup_tasks(), 0);
    assert_eq!(ok_capacity.available_slots(), 2);
    assert_eq!(ok_capacity.epoch_rotations(), 0);
    assert_eq!(ok_capacity.current_epoch(), Some(1));
    tokio::time::sleep(Duration::from_millis(20)).await;
    let reused_epoch = ok_capacity.checkout_client().unwrap();
    assert_eq!(reused_epoch.epoch(), 1);
    let reused = reused_epoch.client().start_session().await.unwrap();
    assert_eq!(
        reused.id(),
        &ok_lsid,
        "definitive safe killSessions must return the session to its isolated client pool"
    );
    drop(reused);

    // Exercise BOTH explicit quarantine (e.g. terminal/body timeout) and armed
    // drop-time quarantine when a sent killSessions outlives the cleanup
    // timeout. Both must retire the whole isolated client epoch, reclaim
    // capacity immediately, and route the next sibling to a brand-new client
    // epoch whose lsid cannot be hit by the delayed kill. (In-progress server
    // `start_transaction()` body timeouts are also verified live against a
    // replica set in `publication_retry_tests`.)
    for drop_armed in [false, true] {
        let kill_calls = Arc::new(AtomicUsize::new(0));
        let kill_started = Arc::new(Notify::new());
        let allow_kill_finish = Arc::new(Notify::new());
        let kill_finished = Arc::new(Notify::new());
        let server_calls = Arc::clone(&kill_calls);
        let server_started = Arc::clone(&kill_started);
        let server_allow = Arc::clone(&allow_kill_finish);
        let server_finished = Arc::clone(&kill_finished);
        let options = super::kill_fixture::options(move || {
            let calls = Arc::clone(&server_calls);
            let started = Arc::clone(&server_started);
            let allow = Arc::clone(&server_allow);
            let finished = Arc::clone(&server_finished);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                started.notify_one();
                allow.notified().await;
                finished.notify_one();
                doc! {"ok": 1}
            }
        })
        .await;
        let capacity = Arc::new(super::QuarantineCapacity::with_limits(
            2,
            Duration::from_millis(80),
            options,
        ));
        let cleanups = Arc::new(Mutex::new(Vec::new()));
        let slot = capacity.try_reserve().unwrap();
        let epoch = capacity.checkout_client().unwrap();
        let initial_epoch = epoch.epoch();
        let raw_session = epoch.client().start_session().await.unwrap();
        let timed_out_lsid = raw_session.id().clone();
        super::TERMINAL_CLEANUP
            .scope(cleanups.clone(), async {
                let (mut session, scope) = super::QuarantinedSession::new(raw_session, epoch, slot);
                scope
                    .run(async {
                        session.arm();
                        if drop_armed {
                            drop(session);
                        } else {
                            session.quarantine();
                        }
                    })
                    .await;
            })
            .await;
        kill_started.notified().await;
        let tasks = std::mem::take(&mut *cleanups.lock().unwrap());
        assert_eq!(tasks.len(), 1, "strictly one cleanup owner per session");
        for task in tasks {
            task.await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(kill_calls.load(Ordering::SeqCst), 1);
        assert_eq!(capacity.active_cleanup_tasks(), 0);
        assert_eq!(capacity.retained_sessions(), 0);
        assert_eq!(capacity.available_slots(), 2);
        assert_eq!(capacity.epoch_rotations(), 1);
        assert_eq!(capacity.current_epoch(), Some(initial_epoch + 1));
        assert_eq!(capacity.retired_clients(), 1);

        // Sibling checkout AFTER cleanup timeout and BEFORE the delayed kill
        // finishes must receive the fresh client epoch with a disjoint lsid.
        let sibling_slot = capacity
            .try_reserve()
            .expect("capacity must be reclaimed immediately after epoch retirement");
        let sibling_epoch = capacity.checkout_client().unwrap();
        assert_eq!(sibling_epoch.epoch(), initial_epoch + 1);
        let sibling_raw = sibling_epoch.client().start_session().await.unwrap();
        let sibling_lsid = sibling_raw.id().clone();
        assert_ne!(
            sibling_lsid, timed_out_lsid,
            "sibling must receive a fresh lsid from the rotated client (drop_armed={drop_armed})"
        );
        let (mut sibling, sibling_scope) =
            super::QuarantinedSession::new(sibling_raw, sibling_epoch, sibling_slot);
        sibling_scope
            .run(async {
                sibling.arm();
                allow_kill_finish.notify_one();
                kill_finished.notified().await;
                assert_ne!(sibling.as_mut().id(), &timed_out_lsid);
                sibling.disarm();
            })
            .await;
        drop(sibling);

        // Even after the delayed kill finishes, follow-up checkouts use the new
        // client epoch and can never see the retired lsid.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let follow_up_epoch = capacity.checkout_client().unwrap();
        assert_eq!(follow_up_epoch.epoch(), initial_epoch + 1);
        let follow_up = follow_up_epoch.client().start_session().await.unwrap();
        assert_ne!(follow_up.id(), &timed_out_lsid);
        assert_eq!(kill_calls.load(Ordering::SeqCst), 1);
        drop(follow_up);
    }

    // Failed killSessions (ambiguous reply loss) with capacity=1 must rotate the
    // isolated client and reclaim the single slot immediately without any TTL.
    let err_capacity = Arc::new(super::QuarantineCapacity::with_limits(
        1,
        Duration::from_millis(200),
        super::kill_fixture::refused().await,
    ));
    let err_slot = err_capacity.try_reserve().unwrap();
    let err_epoch = err_capacity.checkout_client().unwrap();
    let err_raw = err_epoch.client().start_session().await.unwrap();
    let err_lsid = err_raw.id().clone();
    super::join_cleanup(async {
        let (mut session, scope) = super::QuarantinedSession::new(err_raw, err_epoch, err_slot);
        scope
            .run(async {
                session.arm();
                session.quarantine();
            })
            .await;
    })
    .await;
    assert_eq!(err_capacity.retained_sessions(), 0);
    assert_eq!(err_capacity.available_slots(), 1);
    assert_eq!(err_capacity.epoch_rotations(), 1);
    assert_eq!(err_capacity.current_epoch(), Some(2));
    let recovered = err_capacity
        .try_reserve()
        .expect("single slot must be reclaimed immediately after client isolation");
    let err_sibling_epoch = err_capacity.checkout_client().unwrap();
    assert_eq!(err_sibling_epoch.epoch(), 2);
    let err_sibling = err_sibling_epoch.client().start_session().await.unwrap();
    assert_ne!(err_sibling.id(), &err_lsid);
    drop((err_sibling, err_sibling_epoch, recovered));
}

#[tokio::test]
async fn sixty_four_ambiguous_kills_reclaim_all_slots_immediately_without_ttl() {
    use std::sync::Arc;

    let capacity = Arc::new(super::QuarantineCapacity::with_limits(
        super::DEFAULT_QUARANTINE_CAPACITY,
        Duration::from_millis(50),
        super::kill_fixture::refused().await,
    ));

    let mut retired_lsids = Vec::with_capacity(super::DEFAULT_QUARANTINE_CAPACITY);
    for index in 0..super::DEFAULT_QUARANTINE_CAPACITY {
        let slot = capacity
            .try_reserve()
            .expect("slot must remain available across sequential ambiguous kills");
        let epoch = capacity.checkout_client().unwrap();
        assert_eq!(epoch.epoch(), u64::try_from(index + 1).unwrap());
        let raw = epoch.client().start_session().await.unwrap();
        retired_lsids.push(raw.id().clone());
        super::join_cleanup(async {
            let (mut session, scope) = super::QuarantinedSession::new(raw, epoch, slot);
            scope
                .run(async {
                    session.arm();
                    if index % 2 == 1 {
                        drop(session);
                    } else {
                        session.quarantine();
                    }
                })
                .await;
        })
        .await;
    }

    assert_eq!(
        capacity.available_slots(),
        super::DEFAULT_QUARANTINE_CAPACITY
    );
    assert_eq!(capacity.retained_sessions(), 0);
    assert_eq!(capacity.active_cleanup_tasks(), 0);
    assert_eq!(
        capacity.epoch_rotations(),
        super::DEFAULT_QUARANTINE_CAPACITY
    );
    assert_eq!(
        capacity.retired_clients(),
        super::DEFAULT_QUARANTINE_CAPACITY
    );
    assert_eq!(
        capacity.current_epoch(),
        Some(u64::try_from(super::DEFAULT_QUARANTINE_CAPACITY + 1).unwrap())
    );

    // Immediate healthy sibling checkout succeeds before any TTL and gets a
    // brand-new client epoch with a disjoint lsid.
    let healthy_slot = capacity
        .try_reserve()
        .expect("healthy traffic must admit immediately after 64 ambiguous kills");
    let healthy_epoch = capacity.checkout_client().unwrap();
    assert_eq!(
        healthy_epoch.epoch(),
        u64::try_from(super::DEFAULT_QUARANTINE_CAPACITY + 1).unwrap()
    );
    let healthy_session = healthy_epoch.client().start_session().await.unwrap();
    assert!(!retired_lsids.contains(healthy_session.id()));
    drop((healthy_session, healthy_epoch, healthy_slot));
}

#[tokio::test]
async fn quarantine_capacity_bounds_retained_sessions_cleanup_tasks_and_recovers() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use crate::store::agent_write_coordination::AgentWrites;
    use layer2_core::SandboxId;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use tokio::sync::{watch, Notify};

    const CAPACITY: usize = 2;
    let started_kills = Arc::new(AtomicUsize::new(0));
    let both_stalled = Arc::new(Notify::new());
    let (release_tx, release_rx) = watch::channel(false);
    let options = super::kill_fixture::stalled(
        CAPACITY,
        Arc::clone(&started_kills),
        Arc::clone(&both_stalled),
        release_rx,
    )
    .await;
    let capacity = Arc::new(super::QuarantineCapacity::with_limits(
        CAPACITY,
        Duration::from_secs(10),
        options,
    ));
    let admission = Arc::new(MemberAdmission::new("member-bounded".into()));
    let writes = Arc::new(AgentWrites::default());
    let sandbox_id = SandboxId("sbx_bounded_quarantine".into());
    let cleanups = Arc::new(Mutex::new(Vec::new()));

    // Quarantine 2 sessions so both cleanup slots are held by genuinely busy kills.
    for _ in 0..CAPACITY {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let slot = capacity.try_reserve().unwrap();
        let parent_lock = writes
            .lock_sandbox_until(&sandbox_id, deadline)
            .await
            .unwrap();
        let epoch = capacity.checkout_client().unwrap();
        let raw_session = epoch.client().start_session().await.unwrap();
        let permit = admission
            .admit_member("member-bounded", deadline, "bounded_quarantine")
            .await
            .unwrap();
        let guard = super::GuardedSession::from(raw_session);
        let admitted = super::AdmittedTransaction::new(permit, &guard);
        let raw_session = guard.disarm();
        super::TERMINAL_CLEANUP
            .scope(cleanups.clone(), async {
                let (mut session, scope) = super::QuarantinedSession::with_admission(
                    raw_session,
                    epoch,
                    slot,
                    Some(admitted),
                );
                scope
                    .run(async {
                        session.arm();
                        session.quarantine();
                    })
                    .await;
            })
            .await;
        drop(parent_lock);
    }
    if started_kills.load(Ordering::SeqCst) < CAPACITY {
        both_stalled.notified().await;
    }
    assert_eq!(capacity.retained_sessions(), CAPACITY);
    assert_eq!(capacity.active_cleanup_tasks(), CAPACITY);
    assert_eq!(capacity.available_slots(), 0);

    // 4 excess callers must fail IMMEDIATELY with QuarantineCapacityExhausted
    // without waiting, starting transactions, or hoarding permits/parent locks.
    let excess_started = Instant::now();
    let outcomes: Vec<_> = (0..4).map(|_| capacity.try_reserve()).collect();
    let excess_elapsed = excess_started.elapsed();
    assert!(
        outcomes
            .iter()
            .all(|result| matches!(result, Err(super::QuarantineCapacityExhausted))),
        "excess callers must fail immediately with QuarantineCapacityExhausted"
    );
    assert!(
        excess_elapsed < Duration::from_millis(50),
        "excess callers must fail immediately: elapsed={excess_elapsed:?}"
    );
    assert_eq!(capacity.peak_retained_sessions(), CAPACITY);
    assert_eq!(capacity.peak_cleanup_tasks(), CAPACITY);
    assert_eq!(capacity.retained_sessions(), CAPACITY);
    assert_eq!(capacity.active_cleanup_tasks(), CAPACITY);

    // Caller permits and parent Sandbox locks remain promptly acquirable.
    let permit = admission
        .admit_member(
            "member-bounded",
            tokio::time::Instant::now() + Duration::from_millis(50),
            "sibling",
        )
        .await
        .expect("MemberPermit must be released promptly");
    drop(permit);
    let parent = writes
        .lock_sandbox_until(
            &sandbox_id,
            tokio::time::Instant::now() + Duration::from_millis(50),
        )
        .await
        .expect("parent Sandbox lock must be released promptly");
    drop(parent);

    // Release stalled kills and verify full cleanup capacity recovery.
    let _ = release_tx.send(true);
    let tasks = std::mem::take(&mut *cleanups.lock().unwrap());
    assert_eq!(tasks.len(), CAPACITY);
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(capacity.retained_sessions(), 0);
    assert_eq!(capacity.active_cleanup_tasks(), 0);
    assert_eq!(capacity.available_slots(), CAPACITY);
    assert_eq!(capacity.peak_retained_sessions(), CAPACITY);
    assert_eq!(capacity.peak_cleanup_tasks(), CAPACITY);
    assert_eq!(capacity.epoch_rotations(), 0);

    let recovered_a = capacity
        .try_reserve()
        .expect("slot 1 recovers after cleanup");
    let recovered_b = capacity
        .try_reserve()
        .expect("slot 2 recovers after cleanup");
    drop((recovered_a, recovered_b));
}

struct Fixture {
    admin: Client,
    client: Client,
    name: String,
    kill_pause: std::sync::Arc<std::sync::Mutex<Option<KillPause>>>,
}

struct KillPause {
    session: Document,
    started: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("isolated failpoint-enabled replica set");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("cma_terminal_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let kill_pause = std::sync::Arc::new(std::sync::Mutex::new(None::<KillPause>));
        let scheduled = kill_pause.clone();
        options.command_event_handler =
            Some(mongodb::event::EventHandler::callback(move |event| {
                let mongodb::event::command::CommandEvent::Started(event) = event else {
                    return;
                };
                if event.command_name != "killSessions" {
                    return;
                }
                let mut scheduled = scheduled.lock().unwrap();
                let Some(wait) = scheduled.as_ref() else {
                    return;
                };
                let Ok(sessions) = event.command.get_array("killSessions") else {
                    return;
                };
                if sessions.first().and_then(mongodb::bson::Bson::as_document)
                    != Some(&wait.session)
                {
                    return;
                }
                let wait = scheduled.take().unwrap();
                drop(scheduled);
                let _ = wait.started.send(());
                wait.release.recv_timeout(Duration::from_secs(5)).unwrap();
            }));
        let client = Client::with_options(options).unwrap();
        let fixture = Self {
            admin,
            client,
            name,
            kill_pause,
        };
        fixture
            .rows(&fixture.admin)
            .insert_one(doc! {"_id": "row", "value": 0_i32})
            .await
            .unwrap();
        fixture
    }

    fn pause_kill(
        &self,
        session: Document,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (started, reached) = tokio::sync::oneshot::channel();
        let (release, paused) = std::sync::mpsc::channel();
        let previous = self.kill_pause.lock().unwrap().replace(KillPause {
            session,
            started,
            release: paused,
        });
        assert!(previous.is_none());
        (reached, release)
    }

    fn rows(&self, client: &Client) -> Collection<Document> {
        client.database(&self.name).collection("rows")
    }

    /// A transaction holding the row's write lock.
    async fn locked_transaction(&self) -> ClientSession {
        let mut session = self.client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        self.rows(&self.client)
            .update_one(doc! {"_id": "row"}, doc! {"$inc": {"value": 1_i32}})
            .session(&mut session)
            .await
            .unwrap();
        session
    }

    /// Hold `command` on the server, then refuse it, so the server never runs
    /// the terminal command the cancelled caller sent.
    async fn stall(&self, command: &str) {
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
                "data": {
                    "appName": &self.name, "failCommands": [command],
                    "blockConnection": true, "blockTimeMS": 400_i32, "errorCode": 2_i32,
                },
            })
            .await
            .unwrap();
    }

    async fn cancel_mid_send<F: std::future::Future>(&self, command: &str, terminal: F) {
        self.stall(command).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), terminal)
                .await
                .is_err(),
            "the stalled {command} must be in flight when the caller is cancelled"
        );
        tokio::time::sleep(Duration::from_millis(600)).await;
        self.admin
            .database("admin")
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
    }

    /// Another client cannot reuse the cancelled server session, so only a
    /// lock left by its transaction could keep this writer conflicting.
    async fn row_is_free_promptly(&self) {
        let started = Instant::now();
        let mut conflicts = 0;
        loop {
            let mut session = self.admin.start_session().await.unwrap();
            session.start_transaction().await.unwrap();
            let written = self
                .rows(&self.admin)
                .update_one(
                    doc! {"_id": "row"},
                    doc! {"$set": {"writer": "independent"}},
                )
                .session(&mut session)
                .await;
            match written {
                Ok(_) => {
                    session.commit_transaction().await.unwrap();
                    break;
                }
                Err(error) if error.contains_label("TransientTransactionError") => {
                    let _ = session.abort_transaction().await;
                    conflicts += 1;
                }
                Err(error) => panic!("unexpected independent write error: {error}"),
            }
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "a cancelled terminal command stranded the row lock ({conflicts} conflicts)"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn value(&self) -> i32 {
        self.rows(&self.admin)
            .find_one(doc! {"_id": "row"})
            .await
            .unwrap()
            .unwrap()
            .get_i32("value")
            .unwrap()
    }

    async fn cleanup(self) {
        self.admin.database(&self.name).drop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn delayed_cleanup_does_not_interrupt_a_later_write_on_the_same_client() {
    let f = Fixture::new().await;
    // Hold a row from an independent pool so the next writer is observable
    // while a previously scheduled cleanup is still pending.
    let mut blocker = f.admin.start_session().await.unwrap();
    blocker.start_transaction().await.unwrap();
    f.rows(&f.admin)
        .update_one(doc! {"_id": "row"}, doc! {"$inc": {"value": 1_i32}})
        .session(&mut blocker)
        .await
        .unwrap();
    let mut cancelled = f.client.start_session().await.unwrap();
    cancelled.start_transaction().await.unwrap();
    f.rows(&f.client)
        .insert_one(doc! {"_id":"cancelled"})
        .session(&mut cancelled)
        .await
        .unwrap();
    let cancelled_id = cancelled.id().clone();
    let (kill_started, release_kill) = f.pause_kill(cancelled_id.clone());
    let pending = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    super::TERMINAL_CLEANUP
        .scope(pending.clone(), async {
            f.cancel_mid_send("commitTransaction", cancelled.commit_guarded())
                .await;
        })
        .await;
    drop(cancelled);
    tokio::time::timeout(Duration::from_secs(2), kill_started)
        .await
        .unwrap()
        .unwrap();

    let rows = f.rows(&f.client);
    let writer = tokio::spawn(async move {
        rows.update_one(doc! {"_id": "row"}, doc! {"$inc": {"value": 1_i32}})
            .await
    });
    let admin = f.admin.database("admin");
    let writing = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let reply = admin
                .run_command(doc! {"currentOp": 1, "appName": &f.name, "op": "update"})
                .await
                .unwrap();
            if let Some(row) = reply.get_array("inprog").unwrap().first() {
                break row
                    .as_document()
                    .unwrap()
                    .get_document("lsid")
                    .unwrap()
                    .clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("second writer must be waiting on the independent row lock");
    let tasks = std::mem::take(&mut *pending.lock().unwrap());
    assert_eq!(tasks.len(), 1);
    release_kill.send(()).unwrap();
    for task in tasks {
        task.await.unwrap();
    }
    blocker.abort_transaction().await.unwrap();
    let result = writer.await.unwrap();
    let value = f.value().await;
    f.cleanup().await;
    result.unwrap();
    assert_ne!(writing.get("id"), cancelled_id.get("id"));
    assert_eq!(value, 1);
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelling_an_outer_guard_and_its_abort_schedules_only_one_cleanup() {
    let f = Fixture::new().await;
    let pending = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    super::TERMINAL_CLEANUP
        .scope(pending.clone(), async {
            let mut session = super::GuardedSession::new(f.locked_transaction().await, true);
            f.cancel_mid_send("abortTransaction", session.abort_guarded())
                .await;
        })
        .await;
    let tasks = std::mem::take(&mut *pending.lock().unwrap());
    assert_eq!(tasks.len(), 1);
    for task in tasks {
        task.await.unwrap();
    }
    f.row_is_free_promptly().await;
    assert_eq!(f.value().await, 0);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn admitted_session_stays_checked_out_until_cleanup_in_either_drop_order() {
    use std::sync::{Arc, Mutex};
    let f = Fixture::new().await;
    for guard_first in [true, false] {
        let session = super::GuardedSession::from(f.locked_transaction().await);
        let id = session.id().clone();
        let guard = super::AdmittedTransaction::with_permit(None::<MemberPermit>, &session);
        let (kill_started, release_kill) = f.pause_kill(id.clone());
        let pending = Arc::new(Mutex::new(Vec::new()));
        super::TERMINAL_CLEANUP
            .scope(pending.clone(), async {
                if guard_first {
                    drop(guard);
                    drop(session);
                } else {
                    drop(session);
                    drop(guard);
                }
            })
            .await;
        let tasks = std::mem::take(&mut *pending.lock().unwrap());
        assert_eq!(tasks.len(), 1);
        tokio::time::timeout(Duration::from_secs(2), kill_started)
            .await
            .unwrap()
            .unwrap();
        let next = f.client.start_session().await.unwrap();
        assert_ne!(next.id(), &id);
        release_kill.send(()).unwrap();
        for task in tasks {
            task.await.unwrap();
        }
        f.row_is_free_promptly().await;
        assert_eq!(f.value().await, 0);
    }
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelled_abort_mid_send_strands_no_row_lock() {
    let f = Fixture::new().await;
    {
        let mut session = f.locked_transaction().await;
        f.cancel_mid_send("abortTransaction", session.abort_guarded())
            .await;
    }
    f.row_is_free_promptly().await;
    assert_eq!(
        f.value().await,
        0,
        "the cancelled transaction never commits"
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn cancelled_commit_mid_send_resolves_without_stranding_the_row_lock() {
    let f = Fixture::new().await;
    {
        let mut session = f.locked_transaction().await;
        f.cancel_mid_send("commitTransaction", session.commit_guarded())
            .await;
    }
    f.row_is_free_promptly().await;
    // The server refused the stalled commit, so ending the session aborted it.
    assert_eq!(f.value().await, 0);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn completed_terminal_commands_leave_the_session_reusable() {
    let f = Fixture::new().await;
    let mut session = f.locked_transaction().await;
    session.commit_guarded().await.unwrap();
    assert_eq!(f.value().await, 1);
    session.start_transaction().await.unwrap();
    f.rows(&f.client)
        .update_one(doc! {"_id": "row"}, doc! {"$inc": {"value": 1_i32}})
        .session(&mut session)
        .await
        .unwrap();
    session.abort_guarded().await.unwrap();
    // A completed command disarms its guard: the same session keeps working.
    session.start_transaction().await.unwrap();
    f.rows(&f.client)
        .update_one(doc! {"_id": "row"}, doc! {"$inc": {"value": 1_i32}})
        .session(&mut session)
        .await
        .unwrap();
    session.commit_guarded().await.unwrap();
    assert_eq!(f.value().await, 2);
    drop(session);
    f.cleanup().await;
}
