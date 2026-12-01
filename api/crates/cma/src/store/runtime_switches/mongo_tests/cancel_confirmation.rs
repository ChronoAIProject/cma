use mongodb::event::{command::CommandEvent, EventHandler};
use tokio::{sync::Notify, time::timeout};

use super::*;
use crate::store::transaction_terminal::join_cleanup;

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set with enableTestCommands"]
async fn cancelled_confirmation_releases_the_transaction_for_another_replica() {
    check_cancelled_confirmation(
        doc! {"errorCode": 1, "errorLabels": ["UnknownTransactionCommitResult"]},
        false,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set with enableTestCommands"]
async fn cancelled_confirmation_preserves_the_committed_receipt() {
    check_cancelled_confirmation(
        doc! {
            "writeConcernError": {
                "code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "fixture lost acknowledgment",
            },
            "errorLabels": ["UnknownTransactionCommitResult"],
        },
        true,
    )
    .await;
}

async fn check_cancelled_confirmation(failure: Document, committed: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("runtime_switch_cancel_{}", Uuid::new_v4().simple());
    let epoch = Uuid::new_v4();
    let first_revision = Revision::ZERO.next().unwrap();
    let change = command(epoch, first_revision);
    let id = change.id();
    let confirming = Arc::new(Notify::new());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.command_event_handler = Some(confirmation_barrier(id, Arc::clone(&confirming)));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&name);
    let admin = client.database("admin");
    while schema::apply_next(&database).await.unwrap() {}
    let writer = Arc::new(
        MongoRuntimeSwitchStore::connect(database.clone())
            .await
            .unwrap(),
    );
    let subject = SubjectId::new("operator-fixture");
    SeedPlan::dry_run(&[RegistryV1::defaults(Scope::AgentManager)])
        .unwrap()
        .initialize(
            &writer,
            ChangeId {
                epoch,
                operation_id: Uuid::new_v4(),
            },
            subject.clone(),
        )
        .await
        .unwrap();
    let caller = Caller::new(subject, Authorization::new([Capability::ConfigurePlatform]));
    let service = RuntimeSwitchService::new(
        writer,
        Arc::new(SnapshotCell::platform(Scope::AgentManager)),
    )
    .with_writes_enabled(true);
    set_failpoint(&admin, &name, "commitTransaction", failure, 20).await;
    let reached_confirmation = join_cleanup(async {
        tokio::select! {
            biased;
            reached = timeout(Duration::from_secs(5), confirming.notified()) => reached.is_ok(),
            result = service.change(&caller, change.clone()) => {
                panic!("change returned before the confirmation barrier: {result:?}")
            }
        }
    })
    .await;
    off(&admin).await;
    assert!(
        reached_confirmation,
        "change never reached receipt confirmation"
    );

    // An independent pool cannot accidentally abort the old transaction
    // by reusing its session for the retry.
    let peer_client = Client::with_uri_str(&uri).await.unwrap();
    let peer = Arc::new(
        MongoRuntimeSwitchStore::connect(peer_client.database(&name))
            .await
            .unwrap(),
    );
    let original_receipt = if committed {
        Some(
            timeout(Duration::from_secs(3), async {
                loop {
                    if let Some(receipt) = peer.receipt(id).await.unwrap() {
                        break receipt;
                    }
                    tokio::time::sleep(RECEIPT_CONFIRMATION_INTERVAL).await;
                }
            })
            .await
            .expect("committed receipt must become majority visible"),
        )
    } else {
        assert_eq!(peer.read().await.unwrap().version.revision, first_revision);
        assert_eq!(peer.receipt(id).await.unwrap(), None);
        None
    };
    let peer_service = RuntimeSwitchService::new(
        peer.clone(),
        Arc::new(SnapshotCell::platform(Scope::AgentManager)),
    )
    .with_writes_enabled(true);
    let receipt = timeout(Duration::from_secs(3), peer_service.change(&caller, change))
        .await
        .expect("retry on another replica timed out")
        .expect("retry on another replica must resolve the original operation");
    assert_eq!(receipt.id, id);
    assert_eq!(receipt.version.revision, first_revision.next().unwrap());
    if let Some(original) = original_receipt {
        assert_eq!(receipt, original);
    }
    assert_eq!(peer.read().await.unwrap().version, receipt.version);
    let history = peer.history(epoch, first_revision, 10).await.unwrap();
    assert_eq!(history, vec![receipt]);
    peer_client.database(&name).drop().await.unwrap();
}

fn confirmation_barrier(id: ChangeId, confirming: Arc<Notify>) -> EventHandler<CommandEvent> {
    let key = rows::operation_key(id);
    EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        if event.command_name == "find"
            && event.command.get_str("find").ok() == Some(schema::CHANGES)
            && !event.command.contains_key("autocommit")
            && event
                .command
                .get_document("filter")
                .and_then(|filter| filter.get_str("_id"))
                .ok()
                == Some(key.as_str())
        {
            confirming.notify_one();
        }
    })
}
