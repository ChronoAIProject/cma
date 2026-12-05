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

struct Fixture {
    admin: Client,
    store: MongoAgentOwnership,
    app: String,
    commands: Arc<Mutex<Vec<(String, Document)>>>,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("requires a disposable failpoint-enabled Mongo replica set");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let app = format!("deadline_{}", uuid::Uuid::new_v4().simple());
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let seen = commands.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                seen.lock()
                    .unwrap()
                    .push((event.command_name, event.command));
            }
        }));
        let client = Client::with_options(options).unwrap();
        let mut store = MongoAgentOwnership::open(&client, &app).await.unwrap();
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
        }
    }

    async fn fault(&self, command: &str, mut effect: Document) {
        effect.insert("appName", self.app.as_str());
        effect.insert("failCommands", vec![command]);
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1_i32}, "data": effect,
            })
            .await
            .unwrap();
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

    async fn heartbeat(&self, budget_ms: u64) -> Result<Membership, OwnershipError> {
        self.store
            .heartbeat_until(MEMBER, Instant::now() + Duration::from_millis(budget_ms))
            .await
    }

    async fn heartbeat_with_pending_cleanup(
        &self,
        budget_ms: u64,
    ) -> Result<Membership, OwnershipError> {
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
async fn ordered_heartbeat_reserves_the_response_margin_at_four_hundred_milliseconds() {
    let mut fixture = Fixture::new().await;
    fixture.store.admission = Some(Arc::new(MemberAdmission::with_deadline_ordering(
        MEMBER.into(),
        true,
    )));
    for _ in 0..3 {
        let cutoff = Instant::now() + Duration::from_millis(400);
        let update = fixture
            .store
            .members
            .find_one_and_update(
                doc! {"_id": MEMBER},
                vec![doc! {"$set": {"expires_at": {"$add": ["$$NOW", 400_i32]}}}],
            )
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .unwrap()
            .unwrap();
        let previous_expiry = update.get_datetime("expires_at").unwrap();
        fixture.take_commands();

        let membership = fixture.store.heartbeat_until(MEMBER, cutoff).await.unwrap();
        assert!(Instant::now() < cutoff);
        assert!(membership.members.iter().any(|member| {
            member.instance_id == MEMBER
                && member.expires_at_ms > previous_expiry.timestamp_millis()
        }));
        let commands = fixture.take_commands();
        let mut updates = commands.iter().filter(|(name, _)| name == WRITE);
        let (_, command) = updates.next().unwrap();
        assert!(updates.next().is_none());
        assert!((1..=150).contains(&command.get_i64("maxTimeMS").unwrap()));
    }
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn acknowledged_heartbeat_timeout_releases_admission_and_next_heartbeat_confirms() {
    let fixture = Fixture::new().await;
    let confirmed_until = Instant::now() + Duration::from_secs(2);
    fixture.fault(WRITE, doc! {"errorCode": 50_i32}).await;
    let failed = join_cleanup(fixture.heartbeat(1200)).await;
    let succeeded = fixture.store.heartbeat_until(MEMBER, confirmed_until).await;
    let commands = fixture.take_commands();
    fixture.finish().await;

    assert!(matches!(failed, Err(OwnershipError::Unavailable(_))));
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
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn ambiguous_heartbeat_reply_and_dropped_write_both_end_the_guarded_session() {
    let fixture = Fixture::new().await;
    fixture
        .fault(
            WRITE,
            doc! {"writeConcernError": {"code": 50_i32, "errmsg": "synthetic write concern"}},
        )
        .await;
    let ambiguous = fixture.heartbeat_with_pending_cleanup(1200).await;
    let ambiguous_commands = fixture.take_commands();
    fixture
        .fault(
            WRITE,
            doc! {"blockConnection": true, "blockTimeMS": 700_i32, "errorCode": 2_i32},
        )
        .await;
    let cancelled = fixture.heartbeat_with_pending_cleanup(450).await;
    let cancelled_commands = fixture.take_commands();
    fixture.finish().await;

    assert!(matches!(ambiguous, Err(OwnershipError::Unavailable(_))));
    assert!(matches!(cancelled, Err(OwnershipError::Unavailable(_))));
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
async fn exhausted_queue_budget_dispatches_nothing_and_late_confirmation_is_unavailable() {
    let fixture = Fixture::new().await;
    let permit = fixture
        .store
        .admit_member_write(
            MEMBER,
            Instant::now() + Duration::from_secs(1),
            "publish_connection",
        )
        .await
        .unwrap()
        .unwrap();
    let expired = fixture.heartbeat(80).await;
    let queued_commands = fixture.take_commands();
    drop(permit);

    fixture
        .fault(
            "find",
            doc! {"blockConnection": true, "blockTimeMS": 750_i32},
        )
        .await;
    let late = fixture.heartbeat(550).await;
    let late_commands = fixture.take_commands();
    fixture.finish().await;

    assert!(matches!(expired, Err(OwnershipError::Unavailable(_))));
    assert!(queued_commands.is_empty());
    assert!(matches!(late, Err(OwnershipError::Unavailable(_))));
    assert!(late_commands.iter().any(|(name, _)| name == WRITE));
    assert!(late_commands.iter().any(|(name, _)| name == "find"));
    assert!(late_commands.iter().all(|(name, _)| name != "killSessions"));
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

    assert_eq!(draining, Err(OwnershipError::Stale));
    assert_eq!(expired, Err(OwnershipError::Stale));
    if let Some(row) = row {
        assert_eq!(
            row.get_datetime("expires_at").unwrap().timestamp_millis(),
            0
        );
    }
}
