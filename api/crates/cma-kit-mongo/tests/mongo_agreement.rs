use std::{
    collections::VecDeque,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_kit_mongo::{
    client_options::{ping, readiness},
    session::{bind, open, start_snapshot_transaction},
    topology::require_transaction_topology,
    transactions::{commit_with, CommitFailure, CommitOperation, CommitResolution},
};
use mongodb::{
    bson::{doc, Document},
    error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    event::command::CommandEvent,
    options::{ClientOptions, ReadPreference, ServerAddress},
    Client, ClientSession,
};

#[tokio::test]
#[ignore = "requires an isolated loopback MongoDB replica set"]
async fn mongo_client_ping_reports_primary_loss() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("isolated MongoDB replica set required");
    let mut options = readiness(&uri, "admin").await.unwrap();
    assert!(
        options.direct_connection == Some(true)
            && options.credential.is_none()
            && options.repl_set_name.is_some()
            && matches!(options.hosts.as_slice(), [ServerAddress::Tcp { host, .. }]
                if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())),
        "primary transition requires a directly connected unauthenticated loopback replica set"
    );
    let admin = Client::with_options(options.clone())
        .unwrap()
        .database("admin");
    options.direct_connection = Some(false);
    options.selection_criteria = Some(ReadPreference::Primary.into());
    options.server_selection_timeout = Some(Duration::from_secs(2));
    let probe = Client::with_options(options).unwrap().database("admin");
    ping(&probe).await.unwrap();

    admin
        .run_command(doc! {"replSetStepDown": 8_i32, "force": true})
        .await
        .unwrap();
    assert!(!admin
        .run_command(doc! {"hello": 1_i32})
        .await
        .unwrap()
        .get_bool("isWritablePrimary")
        .unwrap());
    let lost_primary = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if let Err(error) = ping(&probe).await {
                break error;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;

    tokio::time::timeout(Duration::from_secs(20), async {
        while ping(&probe).await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("disposable replica set did not elect a primary again");
    assert!(
        lost_primary.is_ok(),
        "probe never observed the primary step down"
    );
}

struct ScriptedCommit(VecDeque<Result<(), CommitFailure<i32>>>);

impl CommitOperation for ScriptedCommit {
    type Error = i32;

    async fn commit(&mut self) -> Result<(), CommitFailure<i32>> {
        self.0.pop_front().expect("unexpected commit call")
    }
}

struct MongoCommit<'a> {
    session: &'a mut ClientSession,
    unknown_count: usize,
}

impl CommitOperation for MongoCommit<'_> {
    type Error = Error;

    async fn commit(&mut self) -> Result<(), CommitFailure<Error>> {
        let outcome = self.session.commit_transaction().await;
        if outcome
            .as_ref()
            .is_err_and(|error| error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT))
        {
            self.unknown_count += 1;
        }
        outcome.map_err(CommitFailure::from)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for an isolated loopback replica set"]
async fn ambiguous_commit_agrees_with_script_and_persists_once() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("isolated MongoDB replica set required");
    let mut options = ClientOptions::parse(&uri)
        .await
        .unwrap_or_else(|_| panic!("invalid localhost MongoDB fixture URI"));
    assert!(
        options.direct_connection == Some(true)
            && options.credential.is_none()
            && matches!(
                options.hosts.as_slice(),
                [ServerAddress::Tcp { host, .. }]
                    if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            ),
        "failpoints require a directly connected unauthenticated loopback fixture"
    );

    let admin = Client::with_options(options.clone())
        .unwrap()
        .database("admin");
    let fixture = format!("commit_agreement_{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(fixture.clone());
    options.server_selection_timeout = Some(Duration::from_secs(5));
    bind(&mut options, &fixture);
    let commands = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&commands);
    options.command_event_handler = Some(mongodb::event::EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            captured
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&fixture);

    assert!(require_transaction_topology(&database).await.is_ok());
    database.create_collection("entries").await.unwrap();
    let entries = database.collection::<Document>("entries");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    open(&mut session).await.unwrap();
    let row = doc! {"_id": "written-once", "value": 17_i32};
    entries
        .insert_one(row.clone())
        .session(&mut session)
        .await
        .unwrap();

    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1_i32},
            "data": {
                "appName": &fixture,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "fixture ambiguous commit",
                },
            }
        })
        .await
        .unwrap();
    let mut live = MongoCommit {
        session: &mut session,
        unknown_count: 0,
    };
    let live_result = commit_with(&mut live).await;
    let unknown_count = live.unknown_count;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();

    let readback = entries.find_one(doc! {"_id":"written-once"}).await;
    let count = entries.count_documents(doc! {}).await;
    let observed = commands.lock().unwrap().clone();
    database.drop().await.unwrap();

    let mut script = ScriptedCommit(VecDeque::from([Err(CommitFailure::Unknown(50)), Ok(())]));
    assert!(matches!(
        commit_with(&mut script).await,
        CommitResolution::Committed
    ));
    assert!(script.0.is_empty());
    assert!(matches!(live_result, CommitResolution::Committed));
    assert_eq!(unknown_count, 1);
    assert_eq!(readback.unwrap(), Some(row));
    assert_eq!(count.unwrap(), 1);

    let barrier: Vec<_> = observed
        .iter()
        .filter(|(name, command)| {
            name == "aggregate" && command.get_i32("aggregate").ok() == Some(1)
        })
        .collect();
    assert_eq!(barrier.len(), 1);
    let command = &barrier[0].1;
    assert_eq!(command.get_str("$db").unwrap(), fixture);
    assert_eq!(command.get_i32("aggregate").unwrap(), 1);
    assert_eq!(
        command.get_array("pipeline").unwrap(),
        doc! {"value": [{"$documents": [doc! {}]}]}
            .get_array("value")
            .unwrap()
    );
    assert_eq!(
        command
            .get_document("readConcern")
            .unwrap()
            .get_str("level")
            .unwrap(),
        "snapshot"
    );
    assert!(command.get_bool("startTransaction").unwrap());

    let commits: Vec<_> = observed
        .iter()
        .filter(|(name, _)| name == "commitTransaction")
        .collect();
    assert_eq!(commits.len(), 2);
    for (_, commit) in commits {
        assert_eq!(
            commit.get_document("lsid").unwrap(),
            command.get_document("lsid").unwrap()
        );
        assert_eq!(
            commit.get_i64("txnNumber").unwrap(),
            command.get_i64("txnNumber").unwrap()
        );
        assert!(!commit.get_bool("autocommit").unwrap());
    }
    assert_eq!(
        observed.iter().filter(|(name, _)| name == "insert").count(),
        1
    );
}

#[tokio::test]
async fn agreement_control_keeps_the_sixth_reply_unused() {
    let mut script = ScriptedCommit(VecDeque::from([
        Err(CommitFailure::Unknown(1)),
        Err(CommitFailure::Unknown(2)),
        Err(CommitFailure::Unknown(3)),
        Err(CommitFailure::Unknown(4)),
        Err(CommitFailure::Unknown(5)),
        Ok(()),
    ]));
    assert!(matches!(
        commit_with(&mut script).await,
        CommitResolution::Unknown(5)
    ));
    assert!(matches!(script.0.pop_front(), Some(Ok(()))));
    assert!(script.0.is_empty());
}
