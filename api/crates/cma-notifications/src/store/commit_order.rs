//! Index commit order from the MongoDB stream for the notification collection.

use std::time::Duration;

use cma_kit_mongo::{majority_collection, session::start_snapshot_transaction};
use mongodb::{
    bson::{self, doc, Bson, Document, Timestamp},
    change_stream::{
        event::{ChangeStreamEvent, OperationType, ResumeToken},
        ChangeStream,
    },
    Client, Collection, Database,
};
use serde::Deserialize;

use crate::rules::notification_schema;

const CHECKPOINT: &str = "automatic_and_admin_notification_commit_order";
pub(super) const ORDER_FIELD: &str = "commit_order";
pub(super) const ORDER_ID: &str = "inbox_id";

#[derive(Clone, Deserialize)]
struct Checkpoint {
    initial: Timestamp,
    token: Option<ResumeToken>,
}

pub struct NotificationCommitOrder {
    client: Client,
    items: Collection<Document>,
    checkpoints: Collection<Checkpoint>,
}

impl NotificationCommitOrder {
    /// Bind the source stream and its checkpoint to the existing notice collections.
    // formal: core — Bind Mongo handles to the notification schema. | rules::notification_schema
    pub fn new(database: &Database) -> Self {
        let schema = notification_schema();
        Self {
            client: database.client().clone(),
            items: majority_collection(database, schema.items),
            checkpoints: majority_collection(database, schema.commands),
        }
    }

    /// Set the start boundary before the application enables notification producers.
    // formal: core — Retain the first source boundary or use the original checkpoint. | inbox::plan_commit_checkpoint
    pub async fn prepare(&self) -> mongodb::error::Result<()> {
        if self.checkpoint().await?.is_some() {
            return Ok(());
        }
        let mut session = self.client.start_session().await?;
        let unpublished = self
            .items
            .find_one(doc! { "$or": [
                { "audience.kind": { "$exists": true } },
                { "recipient": { "$exists": true } },
            ], ORDER_FIELD: { "$exists": false } })
            .session(&mut session)
            .await?;
        let existing = if unpublished.is_some() {
            self.checkpoint().await?.is_some()
        } else {
            false
        };
        // MongoDB assigns operationTime to the committed majority read.
        let initial = crate::inbox::plan_commit_checkpoint(
            unpublished.is_some(),
            existing,
            session.operation_time(),
        )
        .map_err(mongodb::error::Error::custom)?;
        self.checkpoints
            .clone_with_type::<Document>()
            .update_one(
                doc! { "_id": CHECKPOINT },
                doc! { "$setOnInsert": { "initial": initial } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    // formal: no decision — Read only the durable notification change-stream checkpoint.
    async fn checkpoint(&self) -> mongodb::error::Result<Option<Checkpoint>> {
        self.checkpoints.find_one(doc! { "_id": CHECKPOINT }).await
    }

    // formal: core — Watch inserts and choose the source boundary from the retained checkpoint. | inbox::plan_commit_stream_start
    async fn stream(
        &self,
        checkpoint: &Checkpoint,
    ) -> mongodb::error::Result<ChangeStream<ChangeStreamEvent<Document>>> {
        let watch = self
            .items
            .watch()
            .pipeline([doc! { "$match": {
                "operationType": "insert",
                "$or": [
                    { "fullDocument.audience.kind": { "$exists": true } },
                    { "fullDocument.recipient": { "$exists": true } },
                ],
            }}])
            .max_await_time(Duration::from_secs(2));
        match crate::inbox::plan_commit_stream_start(checkpoint.initial, checkpoint.token.as_ref())
        {
            crate::inbox::CommitStreamStart::Resume(token) => {
                watch.resume_after(token.clone()).await
            }
            crate::inbox::CommitStreamStart::From(initial) => {
                watch.start_at_operation_time(initial).await
            }
        }
    }

    /// Process one bounded batch. An empty source batch advances the resume checkpoint.
    // formal: core — Apply MongoDB's committed insert timestamp and move the durable checkpoint with it. | inbox::plan_commit_order
    pub async fn index_batch(&self) -> mongodb::error::Result<()> {
        let mut checkpoint = self.checkpoint().await?.ok_or_else(|| {
            mongodb::error::Error::custom("notification commit order has no checkpoint")
        })?;
        let mut stream = self.stream(&checkpoint).await?;
        for _ in 0..32 {
            let event = stream.next_if_any().await?;
            let (token, order) = match event {
                Some(event) => {
                    let insert = event.operation_type == OperationType::Insert;
                    let stamp = event.cluster_time.map(|time| (time.time, time.increment));
                    let id = event.document_key.and_then(|mut key| key.remove("_id"));
                    let order =
                        crate::inbox::plan_commit_order(insert, id, stamp).ok_or_else(|| {
                            mongodb::error::Error::custom("invalid notification insert event")
                        })?;
                    (event.id, Some(order))
                }
                None => {
                    let Some(token) = stream.resume_token() else {
                        return Ok(());
                    };
                    (token, None)
                }
            };
            if !self.advance(&checkpoint, &token, order.as_ref()).await? {
                return Ok(());
            }
            checkpoint.token = Some(token);
            if order.is_none() {
                break;
            }
        }
        Ok(())
    }

    // formal: core — Save the exact insert stamp and its successor resume token atomically. | rules::expiry_millis
    async fn advance(
        &self,
        checkpoint: &Checkpoint,
        token: &ResumeToken,
        order: Option<&crate::inbox::NoticeCommitOrder<Bson>>,
    ) -> mongodb::error::Result<bool> {
        let previous = checkpoint
            .token
            .as_ref()
            .map(bson::serialize_to_bson)
            .transpose()?;
        let next = bson::serialize_to_bson(token)?;
        let mut session = self.client.start_session().await?;
        start_snapshot_transaction(&mut session).await?;
        let result = self
            .apply_in_session(previous, next, order, &mut session)
            .await;
        match result {
            Ok(true) => {
                session.commit_transaction().await?;
                Ok(true)
            }
            other => {
                let _ = session.abort_transaction().await;
                other
            }
        }
    }

    // formal: core — Save the exact BSON resume token and order stamp in the caller's session. | rules::expiry_millis
    async fn apply_in_session(
        &self,
        previous: Option<Bson>,
        next: Bson,
        order: Option<&crate::inbox::NoticeCommitOrder<Bson>>,
        session: &mut mongodb::ClientSession,
    ) -> mongodb::error::Result<bool> {
        let claimed = self
            .checkpoints
            .update_one(
                doc! { "_id": CHECKPOINT, "token": previous.unwrap_or(Bson::Null) },
                doc! { "$set": { "token": next } },
            )
            .session(&mut *session)
            .await?;
        if claimed.matched_count == 0 {
            return Ok(false);
        }
        if let Some(order) = order {
            let stamp = Timestamp {
                time: order.seconds,
                increment: order.increment,
            };
            let id = match &order.id {
                Bson::String(id) => id.clone(),
                Bson::Document(key) => super::inbox::automatic_id(key)
                    .map_err(|_| mongodb::error::Error::custom("invalid automatic inbox ID"))?,
                _ => {
                    return Err(mongodb::error::Error::custom(
                        "invalid notification insert ID",
                    ))
                }
            };
            let mut update = doc! { ORDER_FIELD: stamp, ORDER_ID: id };
            if matches!(&order.id, Bson::Document(_)) {
                let expiry = crate::rules::expiry_millis(i64::from(order.seconds), 30 * 86_400)
                    .ok_or_else(|| {
                        mongodb::error::Error::custom("invalid automatic notice retention")
                    })?;
                update.insert("expires_at", bson::DateTime::from_millis(expiry));
            }
            self.items
                .update_one(
                    doc! { "_id": &order.id, ORDER_FIELD: { "$exists": false } },
                    doc! { "$set": update },
                )
                .session(session)
                .await?;
        }
        Ok(true)
    }
}
