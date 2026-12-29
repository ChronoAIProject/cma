use super::*;
use layer2_core::{ActivityAction, ActivityOutcome, ActivityQuery, ActivityRecord, ActivityStore};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn activity_batch_is_majority_unordered_idempotent_and_cursor_readable() {
    let (admin, name) = database().await;
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = commands.clone();
    let reads = Arc::new(Mutex::new(Vec::new()));
    let read_commands = reads.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "insert" {
                observed.lock().unwrap().push(event.command);
            } else if event.command_name == "find"
                && event
                    .command
                    .get_document("filter")
                    .and_then(|filter| filter.get_document("_id"))
                    .is_ok_and(|id| id.contains_key("$in"))
            {
                read_commands.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = crate::store::activity::open(&client, &name, Duration::from_secs(90 * 86_400))
        .await
        .unwrap();
    let records: Vec<_> = (0..5)
        .map(|_| {
            let mut record = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
            record.at = "2001-01-01T00:00:00Z".into();
            record
        })
        .collect();
    store.append_many(&[]).await.unwrap();
    assert!(commands.lock().unwrap().is_empty());
    store.append_many(&records[..3]).await.unwrap();
    // A lost acknowledgement retries existing IDs while still inserting new IDs.
    store.append_many(&records).await.unwrap();
    store.append_many(&records).await.unwrap();
    let documents = admin
        .database(&name)
        .collection::<Document>(ACTIVITY)
        .find(doc! {})
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(documents.len(), records.len());
    for document in &documents {
        assert!(
            document
                .get_datetime("recorded_at")
                .unwrap()
                .timestamp_millis()
                > 1_000_000_000_000
        );
    }
    let mut query = ActivityQuery {
        limit: 2,
        ..ActivityQuery::default()
    };
    let mut read = Vec::new();
    loop {
        let page = store.list(&query).await.unwrap();
        read.extend(page.items);
        query.cursor = page.next_cursor;
        if query.cursor.is_none() {
            break;
        }
    }
    read.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    let mut expected = records.clone();
    for record in &mut expected {
        let persisted = documents
            .iter()
            .find(|document| document.get_str("_id").unwrap() == record.id.0)
            .unwrap();
        assert!(!persisted
            .get_document("record")
            .unwrap()
            .contains_key("recorded_at"));
        record.recorded_at = Some(
            persisted
                .get_datetime("recorded_at")
                .unwrap()
                .try_to_rfc3339_string()
                .unwrap(),
        );
    }
    expected.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    assert_eq!(read, expected);

    // A reservation must not inherit telemetry's duplicate acknowledgement.
    // Unordered writes can still persist a later, unrelated attempt.
    store.reserve_attempts(&[]).await.unwrap();
    let mut collision = records[0].clone();
    collision.outcome = ActivityOutcome::Failed("different".into());
    let fresh = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    assert!(matches!(
        store
            .reserve_attempts(&[collision.clone(), fresh.clone()])
            .await,
        Err(StoreError::Unavailable(_))
    ));
    assert_eq!(
        store.attempt(&records[0].id).await.unwrap().as_ref(),
        Some(&records[0])
    );
    assert_eq!(store.attempt(&fresh.id).await.unwrap(), Some(fresh.clone()));
    assert!(store.attempts(&[]).await.unwrap().is_empty());
    let missing = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    let retained = store
        .attempts(&[records[0].id.clone(), fresh.id.clone(), missing.id])
        .await
        .unwrap();
    assert_eq!(retained.len(), 2);
    assert!(!retained.contains(&collision));
    assert!(retained.contains(&records[0]));
    assert!(retained.contains(&fresh));
    {
        let reads = reads.lock().unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(
            reads[0]
                .get_document("readConcern")
                .unwrap()
                .get_str("level")
                .unwrap(),
            "majority"
        );
    }
    {
        let commands = commands.lock().unwrap();
        assert_eq!(commands.len(), 4);
        for command in commands.iter() {
            assert!(!command.get_bool("ordered").unwrap());
            assert_eq!(
                command
                    .get_document("writeConcern")
                    .unwrap()
                    .get_str("w")
                    .unwrap(),
                "majority"
            );
        }
    }
    // Non-duplicate failures must not be mistaken for a successful retry.
    admin
        .database(&name)
        .run_command(doc! {
            "collMod": ACTIVITY, "validator": { "record.action": "create" },
            "validationLevel": "strict", "validationAction": "error"
        })
        .await
        .unwrap();
    let mut mixed = records;
    mixed.push(ActivityRecord::new(
        ActivityAction::Read,
        ActivityOutcome::Succeeded,
    ));
    assert!(store.append_many(&mixed).await.is_err());
    admin.database(&name).drop().await.unwrap();
}
