//! Owned MongoDB records and session-scoped notification writes.

use std::sync::Arc;

use async_trait::async_trait;
use cma_kit_mongo::{
    majority_collection,
    session::start_snapshot_transaction,
    transactions::{
        commit_with, is_confirmed_body_retry, CommitFailure, CommitOperation, CommitResolution,
    },
};
use cma_types::{Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, oid::ObjectId, DateTime, Document},
    options::{IndexOptions, ReturnDocument},
    Client, ClientSession, Collection, Database, IndexModel,
};
use uuid::Uuid;

use crate::{
    rules::{
        expiry_millis, notification_schema, notification_state_schema,
        plan_admin_presentation_write, presentation_registration, send_capacity_scan, Audience,
        CredentialClass, Registration, Visibility,
    },
    service::{
        self, AdminAudience, AdminMessage, AdminPreview, AdminPublicationInput, AdminWithdrawal,
        PresentationCompletion, PresentationReceipt, RecipientStanding, RetainedAdminSend,
        RetainedWithdrawalItem, SendContinuation, SendError, SendObservation, StoredAdminPreview,
    },
};

mod automatic;
mod commit_order;
pub use automatic::AutomaticNotifications;
pub use commit_order::NotificationCommitOrder;
mod inbox;
mod inbox_token;
pub use inbox::{InboxEntry, InboxPage};
mod records;
use records::{
    command_key, item_audience, preview_key, withdrawal_key, AdminItem, CommandRow, PreviewRow,
};

/// Owner adapters use the same transaction as the notification write.
#[async_trait]
pub trait AdminAuthority: Send + Sync {
    /// Serialize with Account erasure and return the authoritative standing of the subject.
    async fn fence(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding>;

    /// Count the exact target using the directory predicate and snapshot supplied.
    async fn count(
        &self,
        audience: Audience<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<u64>;

    /// Read the recipient's retained subject and first-seen time in Unix seconds.
    async fn registration(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<(String, i64)>>;
}

/// Read-only standing in the same snapshot as the authenticated inbox.
#[async_trait]
pub trait InboxAuthority: AdminAuthority {
    async fn standing(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding>;

    /// Resolve current ownership and presentation fields for an automatic notice.
    async fn automatic_copy(
        &self, subject: &SubjectId, kind: &str, object: &str, cause: &mongodb::bson::Bson,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<(String, Option<service::NotificationLink>)>>;

}

pub struct MongoNotifications {
    client: Client,
    items: Collection<AdminItem>,
    allocator: Collection<Document>,
    previews: Collection<PreviewRow>,
    commands: Collection<CommandRow>,
    receipts: Collection<Document>,
    read_state: Collection<Document>,
    authority: Arc<dyn AdminAuthority>,
}

pub struct MongoInbox {
    store: MongoNotifications,
    authority: Arc<dyn InboxAuthority>,
    page_tokens: inbox_token::PageTokens,
}

/// Declarative indexes for the leased migration runner.
// formal: core — Render the exact collection and index definitions for MongoDB. | rules::notification_schema
pub fn notification_indexes() -> [(&'static str, Vec<IndexModel>); 4] {
    let schema = notification_schema();
    let state = notification_state_schema();
    let ttl = IndexOptions::builder()
        .expire_after(std::time::Duration::from_secs(schema.expire_after_seconds))
        .build();
    let index = |fields: &[(&str, i32)]| {
        IndexModel::builder()
            .keys(
                fields
                    .iter()
                    .map(|&(field, direction)| (field.to_owned(), direction.into()))
                    .collect::<Document>(),
            )
            .build()
    };
    let mut expiry = index(&[schema.expiry]);
    expiry.options = Some(ttl);
    let mut receipt_identity = index(&state.receipt_identity);
    receipt_identity.options = Some(
        IndexOptions::builder()
            .unique(state.receipt_identity_unique)
            .build(),
    );
    [
        (
            schema.items,
            vec![
                expiry.clone(),
                index(&schema.inbox),
                index(&[schema.sender]),
                index(&[("recipient", 1), ("personal_number", 1)]),
                index(&[(commit_order::ORDER_FIELD, -1), (commit_order::ORDER_ID, -1)]),
            ],
        ),
        (
            schema.commands,
            vec![
                expiry.clone(),
                index(&[schema.actor]),
                index(&[schema.recipient]),
            ],
        ),
        (
            state.read_state,
            vec![
                index(&state.sparse_read_marks),
                index(&[("subject", 1), ("personal_number", 1)]),
                expiry.clone(),
            ],
        ),
        (state.receipts, vec![receipt_identity, expiry]),
    ]
}

impl MongoNotifications {
    /// Bind majority-durable handles. Index creation belongs to migrations.
    // formal: core — Use the declared collection names with the Mongo kit's majority handles. | rules::notification_schema
    pub fn new(database: &Database, authority: Arc<dyn AdminAuthority>) -> Self {
        let schema = notification_schema();
        let items = majority_collection::<AdminItem>(database, schema.items);
        let previews = majority_collection::<PreviewRow>(database, schema.commands);
        Self {
            client: database.client().clone(),
            allocator: items.clone_with_type(),
            commands: previews.clone_with_type(),
            receipts: majority_collection(database, notification_state_schema().receipts),
            read_state: majority_collection(database, notification_state_schema().read_state),
            items,
            previews,
            authority,
        }
    }

    /// Acknowledge an administrator item using a credential class verified by the caller.
    // formal: core — Select the presentation item ID, then run the fenced receipt plans and apply the observed completion. | service::presentation_item_id
    pub fn present_admin_item<'a>(
        &'a self,
        subject: &'a SubjectId,
        class: CredentialClass,
        id: &'a str,
        now_millis: i64,
    ) -> impl std::future::Future<Output = Result<Option<i64>, SendError>> + Send + 'a {
        let candidate = service::presentation_item_id(id);
        async move {
            let Some(id) = candidate else {
                return Ok(None);
            };
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| SendError::Unavailable)?;
            start_snapshot_transaction(&mut session)
                .await
                .map_err(|_| SendError::Unavailable)?;
            let first: Result<Option<i64>, StoreFailure> = async {
                service::notification_write_admission(self.authority.fence(subject, &mut session).await)?;
                let Some(item) = self
                    .items
                    .find_one(doc! { "_id": id })
                    .session(&mut session)
                    .await?
                else {
                    return Ok(None);
                };
                let audience = crate::rules::retained_item_audience(
                    item.audience
                        .get_str("kind")
                        .map_err(|_| SendError::Corrupt)?,
                    item.audience.get_str("value").ok(),
                    item.audience.get_i64("value").ok(),
                )
                .ok_or(SendError::Corrupt)?;
                let visibility = Visibility {
                    audience,
                    withdrawn: item.withdrawn,
                    expires_at: item.expires_at.timestamp_millis(),
                };
                let registered = match presentation_registration(visibility, subject, now_millis) {
                    Some(subject) => self.authority.registration(subject, &mut session).await?,
                    None => None,
                };
                let registration = registered
                    .as_ref()
                    .map(|(subject, first_seen_at)| Registration {
                        subject,
                        first_seen_at: *first_seen_at,
                    });
                let Some(write) = plan_admin_presentation_write(
                    visibility,
                    &item.id,
                    id,
                    subject.as_str(),
                    registration,
                    now_millis,
                    class,
                ) else {
                    return Ok(None);
                };
                let key = doc! {
                    "recipient": write.recipient,
                    "cause": write.cause,
                    "channel": write.channel,
                    "credential_class": write.credential_class,
                };
                let observed = self
                    .receipts
                    .find_one(key.clone())
                    .session(&mut session)
                    .await?;
                let receipt = match service::plan_presentation_receipt(observed, write) {
                    PresentationReceipt::Retain(prior) => Some(prior),
                    PresentationReceipt::Claim(write) => {
                        // This write conflicts with withdrawal on the notification row
                        // before the transaction can create a receipt in another collection.
                        let claim = self
                            .items
                            .update_one(
                                doc! { "_id": write.cause, "withdrawn": write.fence_withdrawn },
                                doc! { "$set": { (write.fence_field): ObjectId::new() } },
                            )
                            .session(&mut session)
                            .await?;
                        if !service::presentation_claim(claim.matched_count)? {
                            return Ok(None);
                        }
                        self.receipts
                            .find_one_and_update(
                                key,
                                doc! { "$setOnInsert": {
                                    "first_presented_at": DateTime::from_millis(write.first_at_millis),
                                    "expires_at": DateTime::from_millis(write.expires_at_millis),
                                } },
                            )
                            .upsert(write.receipt_upsert)
                            .return_document(if write.receipt_return_after {
                                ReturnDocument::After
                            } else {
                                ReturnDocument::Before
                            })
                            .session(&mut session)
                            .await?
                    }
                };
                Ok(service::retained_presentation_time(receipt.and_then(
                    |row| {
                        row.get_datetime("first_presented_at")
                            .ok()
                            .map(|at| at.timestamp_millis())
                    },
                ))?)
            }
            .await;
            match service::plan_presentation_completion(first) {
                PresentationCompletion::Commit(first) => {
                    let verdict = commit_with(&mut Commit(&mut session)).await;
                    service::committed_presentation(
                        first,
                        matches!(verdict, CommitResolution::Committed),
                    )
                }
                PresentationCompletion::Abort(response) => {
                    let _ = session.abort_transaction().await;
                    response
                }
            }
        }
    }

    /// Withdraw an administrator item and retain the accepted command in the same transaction.
    // formal: core — Apply the verified authority and target plan, then fence and publish the stored withdrawal outcome. | service::plan_admin_withdrawal
    pub fn withdraw_admin<'a>(
        &'a self,
        caller: &'a Caller,
        key: &'a str,
        id: &'a str,
        now_millis: i64,
    ) -> impl std::future::Future<Output = Result<Option<String>, SendError>> + Send + 'a {
        let request = service::plan_admin_withdrawal(
            caller.require(Capability::ConfigurePlatform).is_ok(),
            AdminWithdrawal {
                actor: caller.subject.as_str(),
                key,
                item: id,
                now_millis,
            },
        );
        async move {
            let Some(request) = request? else {
                return Ok(None);
            };
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| SendError::Unavailable)?;
            start_snapshot_transaction(&mut session)
                .await
                .map_err(|_| SendError::Unavailable)?;
            let outcome: Result<Option<String>, StoreFailure> = async {
                service::notification_write_admission(
                    self.authority.fence(&caller.subject, &mut session).await,
                )?;
                let slot = withdrawal_key(request.actor, request.key);
                let previous = self
                    .commands
                    .find_one(doc! { "_id": &slot })
                    .session(&mut session)
                    .await?;
                if let Some(previous) = &previous {
                    if let Some(item) = previous.withdrawal_replay(request)? {
                        return Ok(Some(item.to_owned()));
                    }
                }

                let retained = self
                    .items
                    .find_one(doc! { "_id": request.item })
                    .session(&mut session)
                    .await?;
                let Some(write) = service::plan_withdrawal_write(
                    request,
                    retained.as_ref().map(|row| RetainedWithdrawalItem {
                        id: &row.id,
                        expires_at_millis: row.expires_at.timestamp_millis(),
                        withdrawn: row.withdrawn,
                    }),
                )?
                else {
                    return Ok(None);
                };
                let updated;
                let observed = if write.mark_withdrawn {
                    updated = self
                        .items
                        .find_one_and_update(
                            doc! { "_id": write.item, "withdrawn": false },
                            doc! { "$set": { "withdrawn": true } },
                        )
                        .return_document(ReturnDocument::After)
                        .session(&mut session)
                        .await?;
                    updated.as_ref()
                } else {
                    retained.as_ref()
                };
                let item = service::confirmed_withdrawal(
                    write.item,
                    observed.map(|row| RetainedWithdrawalItem {
                        id: &row.id,
                        expires_at_millis: row.expires_at.timestamp_millis(),
                        withdrawn: row.withdrawn,
                    }),
                )?;
                let audit = self
                    .commands
                    .find_one_and_replace(
                        doc! { "_id": &slot },
                        CommandRow {
                            id: slot,
                            actor: write.request.actor.into(),
                            key: write.request.key.into(),
                            recipient: None,
                            payload: write.request.item.into(),
                            item_id: item.into(),
                            recorded_at: DateTime::from_millis(write.request.now_millis),
                            expires_at: DateTime::from_millis(write.replay_expires_at_millis),
                        },
                    )
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .session(&mut session)
                    .await?
                    .ok_or(SendError::Corrupt)?;
                let item = audit
                    .withdrawal_replay(write.request)?
                    .ok_or(SendError::Corrupt)?;
                Ok(Some(item.to_owned()))
            }
            .await;
            match outcome {
                Ok(Some(item)) => {
                    let verdict = commit_with(&mut Commit(&mut session)).await;
                    service::committed_withdrawal(
                        item,
                        matches!(verdict, CommitResolution::Committed),
                    )
                }
                other => {
                    let _ = session.abort_transaction().await;
                    other.map_err(service::send_error)
                }
            }
        }
    }

    /// Observe the recipient count and retain the cutoff for a subsequent confirmation.
    // formal: core — Bind the administrator's preview slot and confirm its retained fields before commit. | rules::preview_key_fields
    pub fn preview_admin<'a>(
        &'a self,
        caller: &'a Caller,
        target: AdminAudience,
        now: i64,
    ) -> impl std::future::Future<Output = Result<AdminPreview, SendError>> + Send + 'a {
        let allowed = caller.require(Capability::ConfigurePlatform).is_ok();
        let key = preview_key(caller.subject.as_str());
        async move {
            let plan = service::plan_authorized_admin_preview(allowed, &target, now)?;
            let id = Uuid::new_v4().simple().to_string();
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| SendError::Unavailable)?;
            start_snapshot_transaction(&mut session)
                .await
                .map_err(|_| SendError::Unavailable)?;
            let result = async {
                service::notification_write_admission(
                    self.authority.fence(&caller.subject, &mut session).await,
                )?;
                let observed = self.authority.count(plan.audience, &mut session).await?;
                let publication = service::admin_preview_publication(id, plan, observed)?;
                let row = PreviewRow {
                    key: key.clone(),
                    id: publication.reply.id.clone(),
                    actor: caller.subject.as_str().into(),
                    target: plan.target.clone(),
                    cutoff: plan.cutoff,
                    recipients: publication.stored_recipients,
                    expires_at: DateTime::from_millis(publication.expires_at_millis),
                };
                self.previews
                    .replace_one(doc! { "_id": &key }, row)
                    .upsert(true)
                    .session(&mut session)
                    .await?;
                let retained = self
                    .previews
                    .find_one(doc! { "_id": key })
                    .session(&mut session)
                    .await?;
                Ok::<_, StoreFailure>(service::confirm_admin_preview_write(
                    caller.subject.as_str(),
                    plan,
                    publication,
                    retained.as_ref().map(|row| StoredAdminPreview {
                        id: &row.id,
                        administrator: &row.actor,
                        target: &row.target,
                        cutoff: row.cutoff,
                        recipients: row.recipients,
                        expires_at_millis: row.expires_at.timestamp_millis(),
                    }),
                )?)
            }
            .await;
            let reply = match result {
                Ok(reply) => reply,
                Err(error) => {
                    let _ = session.abort_transaction().await;
                    return Err(service::send_error(error));
                }
            };
            let verdict = commit_with(&mut Commit(&mut session)).await;
            service::committed_admin_preview(reply, matches!(verdict, CommitResolution::Committed))
        }
    }

    /// Atomically publish one notification and retain the original command outcome.
    // formal: core — Authorize and validate before opening the transaction, then dispatch its observed result. | service::authorize_admin_send
    pub fn send_admin<'a>(
        &'a self,
        caller: &'a Caller,
        key: &'a str,
        preview: &'a str,
        message: &'a AdminMessage,
        now: i64,
    ) -> impl std::future::Future<Output = Result<String, SendError>> + Send + 'a {
        let admitted = service::authorize_admin_send(
            caller.require(Capability::ConfigurePlatform).is_ok(),
            &message.target,
            key.as_bytes(),
            &message.text,
        );
        async move {
            admitted?;
            let payload = serde_json::to_string(message).map_err(|_| SendError::Invalid)?;
            let attempt = SendAttempt {
                caller,
                key,
                preview,
                message,
                payload,
                now,
                item_id: format!("ntf_{}", Uuid::new_v4().simple()),
            };
            let mut attempt_number = 0;
            loop {
                let mut session = self
                    .client
                    .start_session()
                    .await
                    .map_err(|_| SendError::Unavailable)?;
                start_snapshot_transaction(&mut session)
                    .await
                    .map_err(|_| SendError::Unavailable)?;
                let observed = match self.send_in_session(&attempt, &mut session).await {
                    Ok(id) => service::observe_send_commit(
                        id,
                        commit_with(&mut Commit(&mut session)).await,
                    ),
                    Err(error) => {
                        let _ = session.abort_transaction().await;
                        match error {
                            StoreFailure::Domain(error) => SendObservation::DomainRefusal(error),
                            StoreFailure::Driver(driver) if is_confirmed_body_retry(&driver) => {
                                SendObservation::ConfirmedRetry
                            }
                            StoreFailure::Driver(_) => SendObservation::FailedBody,
                        }
                    }
                };
                match service::send_continuation(attempt_number, observed) {
                    SendContinuation::Complete(id) => return Ok(id),
                    SendContinuation::Retry(next) => attempt_number = next,
                    SendContinuation::Refused(error) => return Err(error),
                }
            }
        }
    }

    // formal: core — Bind the command slot, apply the proved send plans and confirm the insert and retained audit. | rules::send_key_fields
    fn send_in_session<'a>(
        &'a self,
        request: &'a SendAttempt<'a>,
        session: &'a mut ClientSession,
    ) -> impl std::future::Future<Output = Result<String, StoreFailure>> + Send + 'a {
        let actor = request.caller.subject.as_str();
        let command_id = command_key(actor, request.key);
        async move {
            service::notification_write_admission(
                self.authority.fence(&request.caller.subject, session).await,
            )?;
            let retained = self
                .commands
                .find_one(doc! { "_id": &command_id })
                .session(&mut *session)
                .await?;
            if let Some(id) = service::admin_send_replay(
                actor,
                request.key,
                &request.payload,
                retained.as_ref().map(CommandRow::observation),
                request.now,
            )? {
                return Ok(id.into());
            }

            let preview = self
                .previews
                .find_one(doc! { "_id": preview_key(actor), "id": request.preview })
                .session(&mut *session)
                .await?;
            let target = request.message.target.target();
            let retained_preview = preview.as_ref().map(|row| StoredAdminPreview {
                id: &row.id,
                administrator: &row.actor,
                target: &row.target,
                cutoff: row.cutoff,
                recipients: row.recipients,
                expires_at_millis: row.expires_at.timestamp_millis(),
            });
            let confirmation = service::confirm_retained_admin_preview(
                actor,
                request.preview,
                target,
                retained_preview,
                request.now,
            )?;
            let recount = service::plan_confirmed_preview_recount(confirmation);
            if let Some(recipient) = recount.fence_recipient {
                service::notification_write_admission(
                    self.authority
                        .fence(&SubjectId::new(recipient), session)
                        .await,
                )?;
            }
            let recipients = self
                .authority
                .count(recount.audience, &mut *session)
                .await?;
            let audience = service::confirmed_send_audience(confirmation.count, recipients)?;

            let position = self.next_position(session).await?;
            let created_at = expiry(request.now, 0)?;
            let scan = send_capacity_scan(audience, created_at.timestamp_millis());
            let mut population = doc! {
                "audience.kind": scan.kind,
                "expires_at": { "$gt": DateTime::from_millis(scan.expires_after_millis) },
                "withdrawn": scan.withdrawn,
            };
            if let Some(subject) = scan.recipient {
                population.insert("audience.value", subject);
            }
            let retained_items = self
                .items
                .count_documents(population)
                .limit(scan.limit)
                .session(&mut *session)
                .await?;
            service::admit_send_capacity(retained_items)?;
            let publication = service::plan_admin_publication(AdminPublicationInput {
                item_id: &request.item_id,
                position,
                actor,
                key: request.key,
                audience,
                text: &request.message.text,
                link: request.message.link.as_ref(),
                payload: &request.payload,
                created_at_millis: created_at.timestamp_millis(),
            })?;
            let input = &publication.input;
            let inserted = self
                .items
                .insert_one(AdminItem {
                    id: input.item_id.into(),
                    position: input.position,
                    sender: input.actor.into(),
                    audience: item_audience(input.audience),
                    text: input.text.into(),
                    link: input.link.cloned(),
                    created_at: DateTime::from_millis(input.created_at_millis),
                    expires_at: DateTime::from_millis(publication.item_expires_at_millis),
                    withdrawn: false,
                })
                .session(&mut *session)
                .await?;
            self.commands
                .replace_one(
                    doc! { "_id": &command_id },
                    CommandRow {
                        id: command_id.clone(),
                        actor: input.actor.into(),
                        key: input.key.into(),
                        recipient: publication.recipient.map(str::to_owned),
                        payload: input.payload.into(),
                        item_id: input.item_id.into(),
                        recorded_at: DateTime::from_millis(input.created_at_millis),
                        expires_at: DateTime::from_millis(service::send_audit_deadline(
                            publication.command_expires_at_millis,
                        )?),
                    },
                )
                .upsert(true)
                .session(&mut *session)
                .await?;
            let recorded = self
                .commands
                .find_one(doc! { "_id": command_id })
                .session(&mut *session)
                .await?;
            Ok(service::confirm_admin_send(
                &publication,
                inserted.inserted_id.as_str(),
                recorded.as_ref().map(|row| RetainedAdminSend {
                    actor: &row.actor,
                    key: &row.key,
                    payload: &row.payload,
                    item_id: &row.item_id,
                    recipient: row.recipient.as_deref(),
                    recorded_at_millis: row.recorded_at.timestamp_millis(),
                    expires_at_millis: row.expires_at.timestamp_millis(),
                }),
            )?
            .into())
        }
    }

    // formal: core — Apply the exact allocator plan and return its decoded post-image. | service::plan_notification_position
    fn next_position<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> impl std::future::Future<Output = Result<i64, StoreFailure>> + Send + 'a {
        let allocation = service::plan_notification_position();
        async move {
            let row = self
                .allocator
                .find_one_and_update(
                    doc! { "_id": allocation.row_id },
                    doc! { "$inc": { (allocation.position_field): allocation.increment } },
                )
                .upsert(allocation.upsert)
                .return_document(ReturnDocument::After)
                .session(session)
                .await?;
            Ok(service::assigned_position(row.and_then(|row| {
                row.get_i64(allocation.position_field).ok()
            }))?)
        }
    }
}

// formal: core — Convert the checked millisecond value to BSON or project the conversion refusal. | rules::expiry_millis
fn expiry(now: i64, seconds: i64) -> Result<DateTime, SendError> {
    expiry_millis(now, seconds)
        .map(DateTime::from_millis)
        .ok_or(SendError::Invalid)
}

struct SendAttempt<'a> {
    caller: &'a Caller,
    key: &'a str,
    preview: &'a str,
    message: &'a AdminMessage,
    payload: String,
    now: i64,
    item_id: String,
}

type StoreFailure = service::StoreFailure<mongodb::error::Error>;

impl From<SendError> for StoreFailure {
    // formal: no decision — Carry the domain refusal unchanged.
    fn from(error: SendError) -> Self {
        Self::Domain(error)
    }
}

impl From<mongodb::error::Error> for StoreFailure {
    // formal: no decision — Carry the driver error unchanged.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

struct Commit<'a>(&'a mut ClientSession);

impl CommitOperation for Commit<'_> {
    type Error = mongodb::error::Error;

    // The Mongo fixture admin_send_requires_a_live_preview_and_replays_the_original checks the live transaction.
    // formal: blocked — Await the driver's commit and delegate error-label classification to the Mongo kit. | admin_commit_preserves_the_driver_verdict
    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.commit_transaction().await.map_err(Into::into)
    }
}
