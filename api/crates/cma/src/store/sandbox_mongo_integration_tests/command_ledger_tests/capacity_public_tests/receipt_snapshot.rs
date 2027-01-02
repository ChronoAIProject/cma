use super::*;
use crate::store::account_deletions::MongoAccountDeletionStore;
use layer2_core::account_deletion::{AccountDeletionError, AccountDeletionStore, AccountStanding};

struct Standing(MongoAccountDeletionStore);

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.0.erasing(subject).await
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn personal_receipt_refresh_reads_command_and_authority_in_one_snapshot() {
    let (admin, name) = database("receipt_snapshot").await;
    let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = trace.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if matches!(
                event.command_name.as_str(),
                "aggregate" | "find" | "getMore"
            ) {
                observed.lock().unwrap().push(format!(
                    "{} {}",
                    event.command_name,
                    event
                        .command
                        .get_str(&event.command_name)
                        .unwrap_or("cursor")
                ));
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let (store, agent, parent, _, authority, _) = composed_with_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        active_sandbox("sbx_commands"),
        Some((100, true)),
    )
    .await;
    let store = Arc::new((*store).clone().with_access_snapshot_session(true));
    let standing = Arc::new(Standing(
        MongoAccountDeletionStore::open(&client.database(&name))
            .await
            .unwrap(),
    ));
    let access = Arc::new(
        ResourceAccessService::new(store.clone(), authority.clone())
            .with_account_standing(standing.clone()),
    );
    let commands = AgentCommandService::new(store.clone(), access.clone(), authority);
    let reads =
        AgentReadService::new(store.clone(), Arc::new(NoResources)).with_resource_access(access);
    let owner = request(&agent, axum::http::Method::GET, "/", None);
    let context = owner.extensions().get::<CallerContext>().unwrap();
    let command = record(
        store
            .reserve_command(live_request(&agent, &parent, "quiet-owner"))
            .await
            .unwrap(),
    );
    let receipt = cma_conversation_service::CommandStatusReader::new(&commands)
        .command_status(context, None, &command.receipt.envelope.command_id)
        .await
        .unwrap()
        .receipt;
    let held = reads
        .authorize_event_stream(context, None, &agent.id)
        .await
        .unwrap();
    let read = || commands.response_for_receipt_stream(&reads, &held, &receipt, false);
    // An unbound receipt has no output source to inspect. Its independent
    // replay preflight is the original four-read reference for this lookup.
    trace.lock().unwrap().clear();
    let expected = commands
        .response_for_receipt_stream(&reads, &held, &receipt, true)
        .await
        .unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "find agent_commands",
            "find sandbox_admissions",
            "find account_deletions",
            "aggregate agents"
        ]
    );
    for _ in 0..3 {
        trace.lock().unwrap().clear();
        assert_eq!(read().await.unwrap(), expected);
        assert_eq!(
            *trace.lock().unwrap(),
            [
                "find sandbox_admissions",
                "find account_deletions",
                "aggregate agents"
            ]
        );
    }
    // Every original BSON source is legal even when the combined result is not.
    let key = doc! {"_id":receipt.command_id.as_str()};
    let mut row = store
        .agent_commands
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    row.insert("retained_padding", "");
    let padding = 16 * 1024 * 1024 - 64 - mongodb::bson::serialize_to_vec(&row).unwrap().len();
    row.insert("retained_padding", "x".repeat(padding));
    store.agent_commands.delete_one(key.clone()).await.unwrap();
    store.agent_commands.insert_one(row).await.unwrap();
    for (collection, id) in [
        (&store.agents, agent.id.as_str()),
        (&store.sandboxes, parent.id.as_str()),
    ] {
        collection
            .update_one(
                doc! {"_id":id},
                doc! {"$set":{"retained_padding":"x".repeat(9 * 1024 * 1024)}},
            )
            .await
            .unwrap();
    }
    trace.lock().unwrap().clear();
    assert_eq!(read().await.unwrap(), expected);
    assert!(trace
        .lock()
        .unwrap()
        .iter()
        .any(|command| command.starts_with("getMore")));
    store.agent_commands.delete_one(key).await.unwrap();
    assert!(matches!(
        read().await,
        Err(ObservedResponseReadError::Command(
            CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
        ))
    ));
    // A private command miss must not override a concurrent revocation.
    standing
        .0
        .request(&agent.owner, "delete-stream-owner", NOW)
        .await
        .unwrap();
    assert!(matches!(
        read().await,
        Err(ObservedResponseReadError::Header(_))
    ));
    admin.database(&name).drop().await.unwrap();
}
