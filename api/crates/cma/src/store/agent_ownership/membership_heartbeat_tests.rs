use super::*;
use crate::store::agent_ownership::admission::MemberAdmission;
use crate::store::transaction_terminal::join_cleanup;
use mongodb::bson::Bson;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

const MEMBER: &str = "heartbeat-test";
const WRITE: &str = "findAndModify";

#[path = "membership_heartbeat_contention_tests.rs"]
mod contention;

#[derive(Clone, Default)]
struct HeartbeatEvents(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for HeartbeatEvents {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl HeartbeatEvents {
    fn capture(&self) -> tracing::subscriber::DefaultGuard {
        let output = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_max_level(tracing::Level::WARN)
                .with_writer(move || output.clone())
                .finish(),
        )
    }

    fn check(&self, expected: &[&str]) {
        let bytes = self.0.lock().unwrap();
        let lines: Vec<_> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .filter(|line| line.contains("Membership heartbeat was not confirmed"))
            .collect();
        assert_eq!(lines.len(), expected.len(), "{lines:?}");
        for (line, expected) in lines.into_iter().zip(expected) {
            assert!(line.contains(expected), "{line}");
            for field in ["budget_ms=", "elapsed_ms=", "phase_ms=", "remaining_ms="] {
                assert!(line.contains(field), "{line}");
            }
            assert!(!line.contains(MEMBER));
            assert!(!line.contains("synthetic write concern"));
        }
    }
}

struct Fixture {
    admin: Client,
    store: MongoAgentOwnership,
    app: String,
    commands: Arc<Mutex<Vec<(String, Document)>>>,
    heartbeat_commands: Arc<Mutex<(Option<Instant>, Option<Instant>)>>,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_pool_size(None).await
    }

    async fn with_pool_size(pool_size: Option<u32>) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("requires a disposable failpoint-enabled Mongo replica set");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let app = format!("deadline_{}", uuid::Uuid::new_v4().simple());
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        if let Some(size) = pool_size {
            options.max_pool_size = Some(size);
            options.min_pool_size = Some(size);
        }
        options.app_name = Some(app.clone());
        let seen = commands.clone();
        let heartbeat_commands = Arc::new(Mutex::new((None, None)));
        let observed = heartbeat_commands.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Succeeded(reply) = &event {
                if reply.command_name == WRITE {
                    observed.lock().unwrap().0 = Some(Instant::now());
                }
            }
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find" {
                    observed.lock().unwrap().1 = Some(Instant::now());
                }
                seen.lock()
                    .unwrap()
                    .push((event.command_name, event.command));
            }
        }));
        let client = Client::with_options(options.clone()).unwrap();
        let mut store = MongoAgentOwnership::open(&client, &app).await.unwrap();
        store.heartbeat_client = Some(MongoAgentOwnership::heartbeat_client(options).unwrap());
        store
            .register(Member {
                instance_id: MEMBER.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://example.test:8080".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
            })
            .await
            .unwrap();
        store.admission = Some(Arc::new(MemberAdmission::new(MEMBER.into())));
        commands.lock().unwrap().clear();
        Self {
            admin,
            store,
            app,
            commands,
            heartbeat_commands,
        }
    }

    async fn fault(&self, command: &str, effect: Document) -> i64 {
        self.fault_commands(&[command], effect).await
    }

    async fn fault_commands(&self, commands: &[&str], mut effect: Document) -> i64 {
        effect.insert("appName", self.app.as_str());
        effect.insert("failCommands", commands.to_vec());
        // A retryable insert can read the server's own transaction table.
        // Only delay the application-level membership command.
        if !commands.contains(&"killSessions") {
            effect.insert("namespace", self.store.members.namespace().to_string());
        }
        let reply = self
            .admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": commands.len() as i32}, "data": effect,
            })
            .await
            .unwrap();
        reply
            .get_i64("count")
            .or_else(|_| reply.get_i32("count").map(i64::from))
            .unwrap()
    }

    async fn finish(self) {
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": "off",
            })
            .await
            .unwrap();
        self.store.database.drop().await.unwrap();
    }

    fn take_commands(&self) -> Vec<(String, Document)> {
        std::mem::take(&mut *self.commands.lock().unwrap())
    }

    async fn heartbeat(&self, budget_ms: u64) -> Result<Membership, HeartbeatError> {
        self.store
            .heartbeat_until(MEMBER, Instant::now() + Duration::from_millis(budget_ms))
            .await
    }

    async fn heartbeat_with_pending_cleanup(
        &self,
        budget_ms: u64,
    ) -> Result<Membership, HeartbeatError> {
        join_cleanup(async {
            let result = self.heartbeat(budget_ms).await;
            // This test runs on one thread. Poll admission before the spawned
            // cleanup can run and release the previous heartbeat's permit.
            let next = self.store.admit_member_write(
                MEMBER,
                Instant::now() + Duration::from_secs(1),
                "heartbeat",
            );
            tokio::pin!(next);
            assert!(futures_util::poll!(&mut next).is_pending());
            result
        })
        .await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn a_live_heartbeat_reads_the_clock_with_its_majority_membership_view() {
    let fixture = Fixture::new().await;
    let view = fixture.heartbeat(1200).await.unwrap();
    let commands = fixture.take_commands();
    assert_eq!(view.members.len(), 1);
    assert!(view.members[0].expires_at_ms > view.now_ms);
    assert_eq!(commands.iter().filter(|(name, _)| name == WRITE).count(), 1);
    assert!(commands.iter().all(|(name, _)| name != "hello"));
    let reads: Vec<_> = commands.iter().filter(|(name, _)| name == "find").collect();
    assert_eq!(reads.len(), 1);
    let find = &reads[0].1;
    assert_eq!(
        find.get_document("projection")
            .unwrap()
            .get_str("server_now")
            .unwrap(),
        "$$NOW"
    );
    assert_eq!(
        find.get_document("readConcern")
            .unwrap()
            .get_str("level")
            .unwrap(),
        "majority"
    );
    // The projected expiry uses the clock returned by the majority read.
    // Bound that sample between acknowledgement of the write and dispatch of the read.
    use layer2_core::agent_ownership::{
        MaintenancePolicy, MaintenanceStep, MembershipUpdate, OwnershipCoordinator,
    };
    let mut member = view.members[0].clone();
    member.instance_id = "readback-clock".into();
    let manager = OwnershipCoordinator::register_with_policy(
        Arc::new(fixture.store.clone()),
        member,
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    *fixture.heartbeat_commands.lock().unwrap() = (None, None);
    assert!(matches!(
        manager.maintain_step().await.unwrap(),
        MaintenanceStep::Confirmed { .. }
    ));
    let MembershipUpdate::Confirmed(confirmed) = manager.subscribe_membership().borrow().clone()
    else {
        panic!("a live heartbeat must publish confirmed membership");
    };
    let (Some(acknowledged), Some(dispatched)) = *fixture.heartbeat_commands.lock().unwrap() else {
        panic!("expected an acknowledged heartbeat and a membership query");
    };
    assert!(
        (acknowledged..=dispatched).contains(&confirmed.sample_started_at),
        "membership sample must start between write acknowledgement and majority read dispatch"
    );
    fixture.store.members.delete_many(doc! {}).await.unwrap();
    let empty = fixture.store.membership().await.unwrap();
    assert!(empty.members.is_empty());
    assert!(empty.now_ms >= view.now_ms);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn acknowledged_heartbeat_timeout_releases_admission_and_next_heartbeat_confirms() {
    let fixture = Fixture::new().await;
    let events = HeartbeatEvents::default();
    let _guard = events.capture();
    let confirmed_until = Instant::now() + Duration::from_secs(2);
    fixture.fault(WRITE, doc! {"errorCode": 50_i32}).await;
    let failed = join_cleanup(fixture.heartbeat(1200)).await;
    let succeeded = fixture.store.heartbeat_until(MEMBER, confirmed_until).await;
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert_eq!(failed, Err(HeartbeatError::Deadline));
    assert!(succeeded
        .unwrap()
        .members
        .iter()
        .any(|member| member.instance_id == MEMBER));
    let updates: Vec<_> = commands.iter().filter(|(name, _)| name == WRITE).collect();
    assert_eq!(updates.len(), 2);
    let first = &updates[0].1;
    assert!(matches!(first.get_i64("maxTimeMS"), Ok(1..=950)));
    assert_eq!(first.get_bool("upsert").ok(), Some(false));
    assert_eq!(
        first
            .get_document("writeConcern")
            .unwrap()
            .get_str("w")
            .ok(),
        Some("majority")
    );
    assert!(commands.iter().all(|(name, _)| name != "killSessions"));
    events.check(&[r#"phase="write" outcome="server_deadline" driver_code=50"#]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn ambiguous_heartbeat_reply_and_dropped_write_both_end_the_guarded_session() {
    let fixture = Fixture::new().await;
    let events = HeartbeatEvents::default();
    let _guard = events.capture();
    // Even a timeout reply cannot be recovered without a matching post-image.
    fixture
        .store
        .members
        .update_one(doc! {"_id": MEMBER}, doc! {"$set": {"draining": true}})
        .await
        .unwrap();
    fixture
        .fault(
            WRITE,
            doc! {"writeConcernError": {"code": 50_i32, "errmsg": "synthetic write concern"}},
        )
        .await;
    let ambiguous = fixture.heartbeat_with_pending_cleanup(1200).await;
    let ambiguous_commands = fixture.take_commands();
    assert!(ambiguous_commands.iter().all(|(name, _)| name != "find"));
    fixture
        .fault(
            WRITE,
            doc! {"blockConnection": true, "blockTimeMS": 700_i32, "errorCode": 2_i32},
        )
        .await;
    let cancelled = fixture.heartbeat_with_pending_cleanup(450).await;
    let cancelled_commands = fixture.take_commands();
    fixture.finish().await;

    assert!(matches!(
        ambiguous,
        Err(HeartbeatError::Store(OwnershipError::Unavailable(_)))
    ));
    assert_eq!(cancelled, Err(HeartbeatError::Deadline));
    events.check(&[
        r#"phase="write" outcome="store_unavailable" driver_code=50"#,
        r#"phase="write" outcome="deadline""#,
    ]);
    for commands in [ambiguous_commands, cancelled_commands] {
        let (_, write) = commands.iter().find(|(name, _)| name == WRITE).unwrap();
        let (_, cleanup) = commands
            .iter()
            .find(|(name, _)| name == "killSessions")
            .unwrap();
        assert_eq!(
            cleanup.get_array("killSessions").unwrap(),
            &[Bson::Document(write.get_document("lsid").unwrap().clone())]
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn local_heartbeat_confirms_while_a_business_permit_is_still_held() {
    let fixture = Fixture::new().await;
    let busy = fixture
        .store
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(2),
            "publish_connection",
        )
        .await
        .unwrap()
        .unwrap();
    let view = fixture.heartbeat(1200).await.unwrap();
    let commands = fixture.take_commands();
    drop(busy);
    fixture.finish().await;

    assert!(view.members.iter().any(|member| {
        member.instance_id == MEMBER && !member.draining && member.is_live(view.now_ms)
    }));
    assert_eq!(commands.iter().filter(|(name, _)| name == WRITE).count(), 1);
    assert!(commands.iter().any(|(name, _)| name == "find"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn exhausted_queue_budget_dispatches_nothing_and_late_confirmation_is_unavailable() {
    let fixture = Fixture::new().await;
    let events = HeartbeatEvents::default();
    let _guard = events.capture();
    let permit = fixture
        .store
        .admit_member_write(MEMBER, Instant::now() + Duration::from_secs(1), "heartbeat")
        .await
        .unwrap()
        .unwrap();
    let expired = fixture.heartbeat(550).await;
    let queued_commands = fixture.take_commands();
    drop(permit);
    fixture.heartbeat(550).await.unwrap();
    fixture.take_commands();

    fixture
        .fault(
            "find",
            doc! {"blockConnection": true, "blockTimeMS": 750_i32},
        )
        .await;
    let late = fixture.heartbeat(550).await;
    let late_commands = fixture.take_commands();
    fixture.finish().await;

    assert_eq!(expired, Err(HeartbeatError::Deadline));
    assert!(queued_commands.is_empty());
    assert_eq!(late, Err(HeartbeatError::Deadline));
    assert!(late_commands.iter().any(|(name, _)| name == WRITE));
    assert!(late_commands.iter().any(|(name, _)| name == "find"));
    assert!(late_commands.iter().all(|(name, _)| name != "killSessions"));
    events.check(&[
        r#"phase="member_admission" outcome="deadline""#,
        r#"phase="membership_read" outcome="deadline""#,
    ]);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn admitted_heartbeat_refuses_draining_and_expired_members() {
    let fixture = Fixture::new().await;
    fixture.store.heartbeat(MEMBER, true).await.unwrap();
    let draining = fixture.heartbeat(1200).await;
    fixture.store.members.update_one(
        doc! {"_id": MEMBER},
        doc! {"$set": {"draining": false, "expires_at": mongodb::bson::DateTime::from_millis(0)}},
    ).await.unwrap();
    let expired = fixture.heartbeat(1200).await;
    let row = fixture
        .store
        .members
        .find_one(doc! {"_id": MEMBER})
        .await
        .unwrap();
    fixture.finish().await;

    assert_eq!(draining, Err(HeartbeatError::Store(OwnershipError::Stale)));
    assert_eq!(expired, Err(HeartbeatError::Store(OwnershipError::Stale)));
    if let Some(row) = row {
        assert_eq!(
            row.get_datetime("expires_at").unwrap().timestamp_millis(),
            0
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn serving_heartbeat_honors_the_cutoff_with_or_without_admission() {
    for admitted in [false, true] {
        let mut fixture = Fixture::new().await;
        if !admitted {
            fixture.store.admission = None;
        }
        let expired = fixture.store.heartbeat_until(MEMBER, Instant::now()).await;
        let expired_commands = fixture.take_commands();
        fixture
            .fault(
                WRITE,
                doc! {"writeConcernError": {"code": 64_i32, "errmsg": "synthetic write concern"}},
            )
            .await;
        let ambiguous = join_cleanup(fixture.heartbeat(1200)).await;
        let ambiguous_commands = fixture.take_commands();
        let confirmed = fixture.heartbeat(1200).await;
        let confirmed_commands = fixture.take_commands();
        let malformed = [
            Bson::Timestamp(mongodb::bson::Timestamp {
                time: 1,
                increment: 0,
            }),
            Bson::Array(vec![Bson::DateTime(mongodb::bson::DateTime::now())]),
        ];
        for expiry in malformed {
            fixture
                .store
                .members
                .update_one(
                    doc! {"_id": MEMBER},
                    doc! {"$set": {"expires_at": expiry.clone()}},
                )
                .await
                .unwrap();
            assert!(matches!(
                fixture.heartbeat(1200).await,
                Err(HeartbeatError::Store(OwnershipError::Invalid(_)))
            ));
            let row = fixture
                .store
                .members
                .find_one(doc! {"_id": MEMBER})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.get("expires_at"), Some(&expiry));
            assert!(matches!(
                fixture.store.heartbeat(MEMBER, true).await,
                Err(OwnershipError::Invalid(_))
            ));
            let after_drain = fixture
                .store
                .members
                .find_one(doc! {"_id": MEMBER})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(after_drain, row);
        }
        fixture.finish().await;

        assert_eq!(expired, Err(HeartbeatError::Deadline));
        assert!(expired_commands.is_empty());
        assert!(matches!(
            ambiguous,
            Err(HeartbeatError::Store(OwnershipError::Unavailable(_)))
        ));
        assert_eq!(
            ambiguous_commands
                .iter()
                .filter(|(name, _)| name == WRITE)
                .count(),
            1
        );
        assert!(confirmed
            .unwrap()
            .members
            .iter()
            .any(|member| member.instance_id == MEMBER));
        let writes: Vec<_> = confirmed_commands
            .iter()
            .filter(|(name, _)| name == WRITE)
            .collect();
        assert_eq!(writes.len(), 1);
        assert!(matches!(writes[0].1.get_i64("maxTimeMS"), Ok(1..=950)));
        assert!(confirmed_commands.iter().any(|(name, _)| name == "find"));
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn startup_confirmation_does_not_dispatch_a_second_renewal() {
    use layer2_core::agent_ownership::{OwnershipCoordinator, STORE_DEADLINE_MS};

    let mut fixture = Fixture::new().await;
    let startup_id = "startup-heartbeat";
    fixture.store.admission = Some(Arc::new(MemberAdmission::new(startup_id.into())));
    let member = Member {
        instance_id: startup_id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://example.test:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    };
    fixture
        .fault(
            "find",
            doc! {
                "blockConnection": true,
                "blockTimeMS": i32::try_from(STORE_DEADLINE_MS + 500).unwrap(),
            },
        )
        .await;
    let result = OwnershipCoordinator::register(Arc::new(fixture.store.clone()), member).await;
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert!(matches!(result, Err(OwnershipError::Unavailable(_))));
    assert_eq!(
        commands.iter().filter(|(name, _)| name == "insert").count(),
        1
    );
    assert!(commands.iter().any(|(name, _)| name == "find"));
    assert!(commands
        .iter()
        .all(|(name, _)| name != "update" && name != WRITE));
}
