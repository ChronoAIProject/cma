//! Owned MongoDB records and session-scoped notification writes.

use std::sync::Arc;

use async_trait::async_trait;
use cma_kit_mongo::{
    majority_collection,
    session::start_snapshot_transaction,
    signed,
    transactions::{
        commit_with, is_confirmed_body_retry, CommitFailure, CommitOperation, CommitResolution,
    },
    unsigned,
};
use cma_types::{Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::{IndexOptions, ReturnDocument},
    Client, ClientSession, Collection, Database, IndexModel,
};
use uuid::Uuid;

use crate::{
    rules::{
        expiry_millis, has_send_capacity, plan_admin_send, preview_audience,
        resolve_command_replay, valid_direct_subject, valid_message_text, valid_send_key,
        AdminSend, Audience, AudienceCount, CommandIdentity, CommandOperation, CommandReplay,
        MAX_ITEMS_PER_AUDIENCE,
    },
    service::{AdminAudience, AdminMessage, AdminPreview, SendError},
};

mod records;
use records::{command_key, preview_key, AdminItem, CommandRow, PreviewRow};

const ITEMS: &str = "notifications";
const COMMANDS: &str = "notification_commands";
const ALLOCATOR: &str = "inbox_sequence";
const PREVIEW_SECONDS: i64 = 600;
const ITEM_SECONDS: i64 = 30 * 86400;
const REPLAY_SECONDS: i64 = 37 * 86400;
const SEND_ATTEMPTS: usize = 5;

/// Owner adapters use the same transaction as the notification write.
#[async_trait]
pub trait AdminAuthority: Send + Sync {
    /// Serialize with Account erasure and return whether the subject can receive writes.
    async fn fence(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool>;

    /// Count the exact target using the directory predicate and snapshot supplied.
    async fn count(
        &self,
        audience: Audience<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<u64>;
}

pub struct MongoNotifications {
    client: Client,
    items: Collection<AdminItem>,
    allocator: Collection<Document>,
    previews: Collection<PreviewRow>,
    commands: Collection<CommandRow>,
    authority: Arc<dyn AdminAuthority>,
}

/// Declarative indexes for the leased migration runner.
// formal: no decision — Describe the fixed expiry and audience indexes of the owned collections.
pub fn notification_indexes() -> [(&'static str, Vec<IndexModel>); 2] {
    let ttl = IndexOptions::builder()
        .expire_after(std::time::Duration::ZERO)
        .build();
    [
        (
            ITEMS,
            vec![
                IndexModel::builder()
                    .keys(doc! { "expires_at": 1 })
                    .options(ttl.clone())
                    .build(),
                IndexModel::builder()
                    .keys(doc! { "audience.kind": 1, "audience.value": 1, "position": -1 })
                    .build(),
                IndexModel::builder().keys(doc! { "sender": 1 }).build(),
            ],
        ),
        (
            COMMANDS,
            vec![
                IndexModel::builder()
                    .keys(doc! { "expires_at": 1 })
                    .options(ttl)
                    .build(),
                IndexModel::builder().keys(doc! { "actor": 1 }).build(),
                IndexModel::builder().keys(doc! { "recipient": 1 }).build(),
            ],
        ),
    ]
}

impl MongoNotifications {
    /// Bind majority-durable handles. Index creation belongs to migrations.
    // formal: no decision — Bind only the collection names owned by Notifications.
    pub fn new(database: &Database, authority: Arc<dyn AdminAuthority>) -> Self {
        Self {
            client: database.client().clone(),
            items: majority_collection(database, ITEMS),
            allocator: majority_collection(database, ITEMS),
            previews: majority_collection(database, COMMANDS),
            commands: majority_collection(database, COMMANDS),
            authority,
        }
    }

    /// Observe the recipient count and retain the cutoff for a subsequent confirmation.
    // formal: blocked — Authenticate before querying, fence the administrator and retain its snapshot count with the server preview ID. | admin_send_requires_a_live_preview_and_replays_the_original
    pub async fn preview_admin(
        &self,
        caller: &Caller,
        target: AdminAudience,
        now: i64,
    ) -> Result<AdminPreview, SendError> {
        caller
            .require(Capability::ConfigurePlatform)
            .map_err(|_| SendError::Forbidden)?;
        if !valid_target(&target) {
            return Err(SendError::Invalid);
        }
        let id = Uuid::new_v4().simple().to_string();
        let expires_at = expiry(now, PREVIEW_SECONDS)?;
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| SendError::Unavailable)?;
        start_snapshot_transaction(&mut session)
            .await
            .map_err(|_| SendError::Unavailable)?;
        let result = async {
            self.fence(&caller.subject, &mut session).await?;
            let recipients = self.authority.count(target.at(now), &mut session).await?;
            let key = preview_key(caller.subject.as_str());
            let row = PreviewRow {
                key: key.clone(),
                id: id.clone(),
                actor: caller.subject.as_str().into(),
                target,
                cutoff: now,
                recipients: signed(recipients, "notification audience count")
                    .map_err(|_| SendError::Corrupt)?,
                expires_at,
            };
            self.previews
                .replace_one(doc! { "_id": key }, row)
                .upsert(true)
                .session(&mut session)
                .await?;
            Ok::<_, StoreFailure>(recipients)
        }
        .await;
        let recipients = match result {
            Ok(recipients) => recipients,
            Err(error) => {
                let _ = session.abort_transaction().await;
                return Err(error.public());
            }
        };
        match commit_with(&mut Commit(&mut session)).await {
            CommitResolution::Committed => Ok(AdminPreview {
                id,
                recipients,
                expires_at: expires_at.timestamp_millis().div_euclid(1000),
            }),
            _ => Err(SendError::Unavailable),
        }
    }

    /// Atomically publish one notification and retain the original command outcome.
    // formal: blocked — Carry the same normalized message and server ID through the bounded transaction attempts. Only a confirmed abort may retry the body. | admin_send_requires_a_live_preview_and_replays_the_original
    pub async fn send_admin(
        &self,
        caller: &Caller,
        key: &str,
        preview: &str,
        message: &AdminMessage,
        now: i64,
    ) -> Result<String, SendError> {
        caller
            .require(Capability::ConfigurePlatform)
            .map_err(|_| SendError::Forbidden)?;
        if !valid_send(key, message) {
            return Err(SendError::Invalid);
        }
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
        for _ in 0..SEND_ATTEMPTS {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|_| SendError::Unavailable)?;
            start_snapshot_transaction(&mut session)
                .await
                .map_err(|_| SendError::Unavailable)?;
            match self.send_in_session(&attempt, &mut session).await {
                Ok(id) => match commit_with(&mut Commit(&mut session)).await {
                    CommitResolution::Committed => return Ok(id),
                    CommitResolution::Retry(_) => continue,
                    CommitResolution::Unknown(_) | CommitResolution::Failed(_) => {
                        return Err(SendError::Unavailable)
                    }
                },
                Err(error) => {
                    let _ = session.abort_transaction().await;
                    if let StoreFailure::Driver(ref driver) = error {
                        if is_confirmed_body_retry(driver) {
                            continue;
                        }
                    }
                    return Err(error.public());
                }
            }
        }
        Err(SendError::Unavailable)
    }

    // formal: blocked — Read the actual command first, then observe the preview, recipient fence, and current directory count. Write the plan and its replay in the same session. | admin_send_requires_a_live_preview_and_replays_the_original
    async fn send_in_session(
        &self,
        request: &SendAttempt<'_>,
        session: &mut ClientSession,
    ) -> Result<String, StoreFailure> {
        let actor = request.caller.subject.as_str();
        let command_id = command_key(actor, request.key);
        self.fence(&request.caller.subject, session).await?;
        let retained = self
            .commands
            .find_one(doc! { "_id": &command_id })
            .session(&mut *session)
            .await?;
        if retained
            .as_ref()
            .is_some_and(|row| row.actor != actor || row.key != request.key)
        {
            return Err(SendError::Corrupt.into());
        }
        let identity = CommandIdentity {
            actor,
            operation: CommandOperation::Send,
            key: request.key,
        };
        match resolve_command_replay(
            identity,
            &request.payload,
            retained.as_ref().map(CommandRow::observation),
            request.now,
        ) {
            CommandReplay::Original(id) => return Ok(id.into()),
            CommandReplay::Conflict => return Err(SendError::Conflict.into()),
            CommandReplay::Fresh => {}
        }

        let preview = self
            .previews
            .find_one(doc! { "_id": preview_key(actor), "id": request.preview })
            .session(&mut *session)
            .await?
            .ok_or(SendError::Reconfirm)?;
        let confirmed_count = unsigned(preview.recipients, "preview recipient count")
            .map_err(|_| SendError::Corrupt)?;
        let confirmation = preview.observation(confirmed_count);
        let target = request.message.target.target();
        let audience = preview_audience(actor, target, confirmation, request.now)
            .ok_or(SendError::Reconfirm)?;
        if let Audience::Direct(recipient) = audience {
            self.fence(&SubjectId::new(recipient), session).await?;
        }
        let recipients = self.authority.count(audience, &mut *session).await?;
        let plan = plan_admin_send(
            true,
            actor,
            target,
            AudienceCount {
                audience,
                recipients,
            },
            Some(confirmation),
            request.now,
        );
        let audience = match plan {
            AdminSend::Insert { audience } => audience,
            AdminSend::Forbidden => return Err(SendError::Forbidden.into()),
            AdminSend::NoRecipients => return Err(SendError::NoRecipients.into()),
            AdminSend::Reconfirm => return Err(SendError::Reconfirm.into()),
        };

        let position = self.next_position(session).await?;
        let created_at = expiry(request.now, 0)?;
        let recipient = match audience {
            Audience::Direct(subject) => Some(subject.to_owned()),
            Audience::Broadcast(_) => None,
        };
        let mut population = doc! { "expires_at": { "$gt": created_at }, "withdrawn": false };
        match &recipient {
            Some(subject) => {
                population.extend(doc! { "audience.kind": "direct", "audience.value": subject });
            }
            None => {
                population.insert("audience.kind", "broadcast");
            }
        }
        let retained_items = self
            .items
            .count_documents(population)
            .limit(MAX_ITEMS_PER_AUDIENCE)
            .session(&mut *session)
            .await?;
        if !has_send_capacity(retained_items) {
            return Err(SendError::Capacity.into());
        }
        self.items
            .insert_one(AdminItem {
                id: request.item_id.clone(),
                position,
                sender: actor.into(),
                audience: audience.into(),
                text: request.message.text.clone(),
                link: request.message.link.clone(),
                created_at,
                expires_at: expiry(request.now, ITEM_SECONDS)?,
                withdrawn: false,
            })
            .session(&mut *session)
            .await?;
        self.commands
            .replace_one(
                doc! { "_id": &command_id },
                CommandRow {
                    id: command_id,
                    actor: actor.into(),
                    key: request.key.into(),
                    recipient,
                    payload: request.payload.clone(),
                    item_id: request.item_id.clone(),
                    recorded_at: created_at,
                    expires_at: expiry(request.now, REPLAY_SECONDS)?,
                },
            )
            .upsert(true)
            .session(&mut *session)
            .await?;
        Ok(request.item_id.clone())
    }

    // formal: blocked — Carry authoritative standing from the same session before any recipient write. | admin_send_requires_a_live_preview_and_replays_the_original
    async fn fence(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<(), StoreFailure> {
        if self.authority.fence(subject, session).await? {
            Ok(())
        } else {
            Err(SendError::Forbidden.into())
        }
    }

    // formal: blocked — Publish positions in commit order by writing the common allocator in the notification transaction. | admin_send_requires_a_live_preview_and_replays_the_original
    async fn next_position(&self, session: &mut ClientSession) -> Result<i64, StoreFailure> {
        let row = self
            .allocator
            .find_one_and_update(
                doc! { "_id": ALLOCATOR },
                doc! { "$inc": { "position": 1_i64 } },
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .session(session)
            .await?
            .ok_or(SendError::Corrupt)?;
        row.get_i64("position")
            .map_err(|_| SendError::Corrupt.into())
    }
}

// formal: core — Validate the actual plain text and idempotency key before issuing a send. | rules::valid_message_text
fn valid_send(key: &str, message: &AdminMessage) -> bool {
    valid_target(&message.target)
        && valid_send_key(key.as_bytes())
        && valid_message_text(&message.text)
}

// formal: core — Dispatch the request's direct subject to the subject bound. | rules::valid_direct_subject
fn valid_target(target: &AdminAudience) -> bool {
    match target {
        AdminAudience::Direct(subject) => valid_direct_subject(subject.as_str()),
        AdminAudience::Broadcast => true,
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

enum StoreFailure {
    Domain(SendError),
    Driver(mongodb::error::Error),
}

impl StoreFailure {
    // formal: no decision — Project a domain refusal or standard dependency failure.
    fn public(self) -> SendError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(_) => SendError::Unavailable,
        }
    }
}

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

    // formal: blocked — Await the driver's commit and delegate error-label classification to the Mongo kit. | admin_send_requires_a_live_preview_and_replays_the_original
    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.commit_transaction().await.map_err(Into::into)
    }
}
