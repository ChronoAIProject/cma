use super::*;
use crate::sandbox::worker::{fenced_timeout::RollbackCause, native_create::CreateRollbackReceipt};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::{ClientOptions, WriteConcern},
};
use std::sync::Mutex;

pub(super) async fn require_read_only_replay(
    database: &mongodb::Database,
    ctx: &OperationContext,
    cause: RollbackCause,
    receipt: CreateRollbackReceipt,
) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commands);
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            observed
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let reopened = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let rows = database.collection::<Document>("sandboxes");
    let id = doc! {"_id": ctx.sandbox_id.as_str()};
    let original = rows.find_one(id.clone()).await.unwrap().unwrap();
    let lease = original.get_document("op_lease").unwrap();
    let phase = lease.get_str("phase").unwrap();
    assert_eq!(phase, "fencing_rollback");
    let mut document_phase = Document::new();
    document_phase.insert(phase, mongodb::bson::Bson::Null);
    let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
    let terminal = original.get_document("op_terminal_result").unwrap();
    let record_status = original
        .get_document("record")
        .unwrap()
        .get("status")
        .unwrap();
    for (field, malformed, original_value) in [
        (
            "op_lease.phase",
            mongodb::bson::Bson::Document(document_phase),
            lease.get("phase").unwrap(),
        ),
        (
            "op_lease.phase",
            mongodb::bson::Bson::String("executing".into()),
            lease.get("phase").unwrap(),
        ),
        (
            "status",
            mongodb::bson::Bson::String("unrecognized-sandbox-status".into()),
            original.get("status").unwrap(),
        ),
        (
            "record.status",
            mongodb::bson::Bson::Document(doc! {"failed": mongodb::bson::Bson::Null}),
            record_status,
        ),
        (
            "record.status",
            mongodb::bson::Bson::String("active".into()),
            record_status,
        ),
        (
            "op_lease.owner_member",
            mongodb::bson::Bson::String("fixture-other-member".into()),
            lease.get("owner_member").unwrap(),
        ),
        (
            "op_terminal_result.sha256",
            mongodb::bson::Bson::Int64(7),
            terminal.get("sha256").unwrap(),
        ),
    ] {
        let changed = rows
            .update_one(id.clone(), doc! {"$set": {field: malformed}})
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
        let corrupt = rows.find_one(id.clone()).await.unwrap().unwrap();
        commands.lock().unwrap().clear();
        let result = reopened
            .commit_create_rollback(
                ctx,
                allocation_proof(ctx, 0).unwrap(),
                cause,
                receipt.clone(),
                &later,
            )
            .await;
        assert!(
            matches!(result, Err(SandboxStoreError::Corrupt(_))),
            "{field}: {result:?}"
        );
        assert_reads_only(&commands);
        assert_eq!(rows.find_one(id.clone()).await.unwrap().unwrap(), corrupt);
        let restored = rows
            .update_one(id.clone(), doc! {"$set": {field: original_value}})
            .write_concern(WriteConcern::majority())
            .await
            .unwrap();
        assert_eq!(restored.modified_count, 1);
    }
    commands.lock().unwrap().clear();
    assert_eq!(
        reopened
            .commit_create_rollback(
                ctx,
                allocation_proof(ctx, 0).unwrap(),
                cause,
                receipt,
                &later
            )
            .await
            .unwrap(),
        Confirmed::Replayed(()),
    );
    assert_reads_only(&commands);
    assert_eq!(rows.find_one(id).await.unwrap().unwrap(), original);
}

fn assert_reads_only(commands: &Mutex<Vec<(String, Document)>>) {
    let commands = commands.lock().unwrap();
    assert!(commands.iter().any(|(name, _)| name == "find"));
    assert!(
        commands.iter().all(|(name, body)| {
            matches!(name.as_str(), "find" | "endSessions")
                && !body.contains_key("startTransaction")
        }),
        "rollback replay must only read, observed {:?}",
        commands.iter().map(|(name, _)| name).collect::<Vec<_>>()
    );
}
