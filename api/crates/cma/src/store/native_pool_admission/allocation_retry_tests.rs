use super::*;
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client};
use std::sync::Mutex;

struct Fixture {
    admin: Database,
    db: Database,
    writer: MongoNativePoolAdmission,
    app: String,
    inserts: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let app = format!("cma_native_pool_retry_{}", uuid::Uuid::new_v4().simple());
        let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let inserts = Arc::new(Mutex::new(Vec::new()));
        let captured = inserts.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command_name == "insert" {
                for row in event.command.get_array("documents").unwrap() {
                    let id = row.as_document().unwrap().get_str("_id").unwrap();
                    captured.lock().unwrap().push(id.to_owned());
                }
            }
        }));
        let db = Client::with_options(options).unwrap().database(&app);
        let writer = MongoNativePoolAdmission::open(&db, "fixture", "ns", "deployment").unwrap();
        Self {
            admin,
            db,
            writer,
            app,
            inserts,
        }
    }

    async fn fail(&self, commands: &[&str], count: i32, code: i32, label: &str) {
        self.inserts.lock().unwrap().clear();
        self.admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": count},
                "data": {"appName": &self.app, "failCommands": commands.to_vec(),
                    "errorCode": code, "errorLabels": [label]}
            })
            .await
            .unwrap();
    }

    async fn disable(&self) -> Vec<String> {
        self.admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        self.inserts.lock().unwrap().clone()
    }

    async fn assert_gate(&self, config_sha256: &str, active: i64) {
        let gate = self.writer.gate(config_sha256).unwrap();
        let row = self.writer.rows.find_one(doc! {"_id": gate}).await.unwrap();
        assert_eq!(row.map_or(0, |row| row.get_i64("active").unwrap()), active);
        assert_eq!(
            self.writer
                .rows
                .count_documents(doc! {"kind": KIND, "state": "dispatched"})
                .await
                .unwrap(),
            active as u64
        );
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set with failpoints"]
async fn native_pool_allocation_retry_requires_a_confirmed_write_conflict() {
    let fixture = Fixture::new().await;
    let binding = binding();
    let allocation = allocation(&binding);
    let config = allocation.config_sha256;

    for command in ["insert", "commitTransaction"] {
        fixture
            .fail(&[command], 1, 112, "TransientTransactionError")
            .await;
        let result = fixture.writer.reserve(&allocation).await;
        let inserts = fixture.disable().await;
        let permit = result.unwrap();
        assert_eq!(inserts, [permit.clone(), permit.clone()]);
        fixture.assert_gate(config, 1).await;
        fixture.writer.release(&permit).await.unwrap();
    }

    fixture
        .fail(&["insert"], 10, 112, "TransientTransactionError")
        .await;
    let exhausted = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(exhausted, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 3);
    assert!(inserts.iter().all(|permit| permit == &inserts[0]));
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(
            &["insert", "abortTransaction"],
            2,
            112,
            "TransientTransactionError",
        )
        .await;
    let abort_unknown = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(abort_unknown, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(
            &["commitTransaction"],
            20,
            50,
            "UnknownTransactionCommitResult",
        )
        .await;
    let ambiguous = fixture.writer.reserve(&allocation).await;
    let inserts = fixture.disable().await;
    assert!(matches!(ambiguous, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    fixture
        .fail(&["insert"], 1, 112, "TransientTransactionError")
        .await;
    let target = fixture.writer.reserve_target(config).await;
    let inserts = fixture.disable().await;
    assert!(matches!(target, Err(AdapterError::Unavailable(_))));
    assert_eq!(inserts.len(), 1);
    fixture.assert_gate(config, 0).await;

    assert!(fixture.writer.close_for_retirement(&binding).await.unwrap());
    let held = fixture.writer.reserve(&allocation).await;
    assert!(matches!(held, Err(AdapterError::Unavailable(reason))
        if reason == "native pool admission is held or changed concurrently"));
    fixture.assert_gate(config, 0).await;
    fixture.db.drop().await.unwrap();
}
