//! A transaction whose commit or abort is cancelled mid-send must not keep its
//! row locks (#3288).
use super::GuardedTerminal as _;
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
        let client = Client::with_options(options).unwrap();

        let cleanups = Arc::new(Mutex::new(Vec::new()));
        let admission_gate = Arc::new(MemberAdmission::new("member-quarantine".into()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let raw_session = client.start_session().await.unwrap();
        let timed_out_lsid = raw_session.id().clone();
        let unrelated = client.start_session().await.unwrap();

        let admission = if with_permit {
            let permit = admission_gate
                .admit_member("member-quarantine", deadline, "startup_purge_reserve")
                .await
                .unwrap();
            Some(super::AdmittedTransaction::new(permit, &raw_session))
        } else {
            None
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
            super::QuarantinedSession::with_admission(raw_session, admission);
        let sibling_lsid = super::TERMINAL_CLEANUP
            .scope(cleanups.clone(), async {
                quarantine
                    .run(async {
                        session.arm();
                        // Dropping an inner per-command guard (commit_guarded /
                        // abort_guarded) inside QuarantineScope must not schedule a
                        // duplicate kill for the quarantined session.
                        let inner_guard = super::KillOnDrop::arm(session.as_mut());
                        assert!(
                            inner_guard.armed.is_none(),
                            "inner KillOnDrop must defer to the owning QuarantineScope"
                        );
                        drop(inner_guard);
                        assert_eq!(cleanups.lock().unwrap().len(), 0);

                        // A distinct session in the same task remains guarded normally.
                        let other_guard = super::KillOnDrop::arm(&unrelated);
                        assert!(other_guard.armed.is_some());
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
                        // An immediate sibling operation on the same client cannot
                        // check out the quarantined session's lsid while killSessions
                        // is still in flight.
                        let sibling = client.start_session().await.unwrap();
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
    let client = Client::with_options(options).unwrap();

    let cleanups = Arc::new(Mutex::new(Vec::new()));
    let admission_gate = Arc::new(MemberAdmission::new("member-cancel".into()));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let raw_session = client.start_session().await.unwrap();
    let cancelled_lsid = raw_session.id().clone();
    let permit = admission_gate
        .admit_member("member-cancel", deadline, "startup_publish_failed")
        .await
        .unwrap();
    let admission = super::AdmittedTransaction::new(permit, &raw_session);

    super::TERMINAL_CLEANUP
        .scope(cleanups.clone(), async {
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let mut attempt = Box::pin(async move {
                let (mut session, quarantine) =
                    super::QuarantinedSession::with_admission(raw_session, Some(admission));
                quarantine
                    .run(async {
                        session.arm();
                        // Simulate being cancelled mid-commit_guarded with an inner guard.
                        let _inner = super::KillOnDrop::arm(session.as_mut());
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
    let sibling = client.start_session().await.unwrap();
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
    drop(sibling);
    acceptor.abort();
}

struct Fixture {
    admin: Client,
    client: Client,
    name: String,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("isolated failpoint-enabled replica set");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let name = format!("cma_terminal_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let client = Client::with_options(options).unwrap();
        let fixture = Self {
            admin,
            client,
            name,
        };
        fixture
            .rows(&fixture.admin)
            .insert_one(doc! {"_id": "row", "value": 0_i32})
            .await
            .unwrap();
        fixture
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
