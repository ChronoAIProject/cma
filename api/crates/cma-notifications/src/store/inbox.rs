use std::sync::Arc;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

use cma_kit_mongo::{
    session::start_snapshot_transaction,
    transactions::{commit_with, is_confirmed_body_retry, CommitResolution},
};
use cma_types::SubjectId;
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    options::Collation,
    ClientSession, Database,
};
use serde::Serialize;

use super::{
    commit_order::{ORDER_FIELD, ORDER_ID},
    inbox_token::{PageBoundary, PageToken, PageTokens},
    AdminItem, Commit, InboxAuthority, MongoInbox, MongoNotifications, StoreFailure,
};
use crate::{
    inbox::{
        automatic_inbox_id_allowed, falls_after, inbox_unread, plan_inbox_item,
        plan_inbox_page_snapshot, plan_inbox_read_all, plan_inbox_read_all_write,
        plan_inbox_selection, InboxItem, InboxPositions, InboxSelection, InboxSnapshot,
        InboxSubject, NoticeCommitOrder,
    },
    rules::{
        plan_admin_presentation_write, retained_item_audience, Audience, Registration, Visibility,
    },
    service::{
        notification_write_admission, observe_send_commit, plan_notification_position,
        send_continuation, NotificationLink, SendContinuation, SendError, SendObservation,
    },
};

const PAGE_SIZE: usize = 25;
const AUTOMATIC_PREFIX: &str = "automatic.";

#[derive(Serialize)]
pub struct InboxEntry {
    pub id: String,
    pub text: String,
    pub read: bool,
    pub link: Option<NotificationLink>,
}

#[derive(Serialize)]
pub struct InboxPage {
    pub items: Vec<InboxEntry>,
    pub unread_count: u64,
    pub watermark: Option<String>,
    pub next: Option<String>,
}

impl MongoInbox {
    // formal: core — Bind the same directory and account authority to the owned notification handles. | rules::notification_schema
    pub fn new(database: &Database, authority: Arc<dyn InboxAuthority>, key: &[u8; 32]) -> Self {
        Self {
            store: MongoNotifications::new(database, authority.clone()),
            authority,
            page_tokens: PageTokens::new(key),
        }
    }

    // formal: core — Read the authorized snapshot, execute the inbox selection and project exact read state. | service::send_error
    pub fn list<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        cursor: Option<&'a str>,
        now: i64,
    ) -> impl std::future::Future<Output = Result<InboxPage, SendError>> + Send + 'a {
        async move {
            let cursor = cursor
                .map(|wire| self.page_tokens.decode(wire))
                .transpose()?;
            let subject = SubjectId::new(owner.subject());
            let mut session = self.transaction().await?;
            let result = self
                .list_in_session(owner, &subject, cursor.as_ref(), now, &mut session)
                .await;
            let _ = session.abort_transaction().await;
            result.map_err(super::service::send_error)
        }
    }

    // formal: core — Apply one retained subject, registration and read boundary to all three Mongo queries. | MongoDB snapshot | Apply the exact retained subject, both caps and the strict cursor to the original snapshot rows. | inbox::falls_after
    fn list_in_session<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        subject: &'a SubjectId,
        cursor: Option<&'a PageToken>,
        now: i64,
        session: &'a mut ClientSession,
    ) -> impl std::future::Future<Output = Result<InboxPage, StoreFailure>> + Send + 'a {
        async move {
            notification_write_admission(self.authority.standing(subject, session).await)?;
            let registration = self.authority.registration(subject, session).await?;
            let committed = self.committed_positions(subject, session).await?;
            let boundary =
                plan_inbox_page_snapshot(owner, committed, cursor.map(PageToken::snapshot))
                    .ok_or(SendError::Invalid)?;
            let before = cursor
                .map(|token| token.before.as_ref().ok_or(SendError::Invalid))
                .transpose()?;
            let selection =
                plan_inbox_selection(owner, observed_registration(&registration), now, None)
                    .ok_or(SendError::Invalid)?;
            let mut administrator = selection_filter(selection);
            administrator.insert(
                "position",
                doc! { "$gt": 0_i64, "$lte": boundary.administrator as i64 },
            );
            let personal = doc! {
                "recipient": selection.subject,
                "personal_number": { "$gt": 0_i64, "$lte": boundary.personal as i64 },
                "$or": [
                    { "expires_at": { "$gt": DateTime::from_millis(now) } },
                    { ORDER_FIELD: { "$exists": false } },
                ],
            };
            let scoped = doc! { "$or": [&administrator, &personal] };
            let items = self.store.items.clone_with_type::<Document>();
            if items
                .find_one(
                    doc! { "$and": [scoped.clone(), doc! { ORDER_FIELD: { "$exists": false } }] },
                )
                .projection(doc! { "_id": 1 })
                .session(&mut *session)
                .await?
                .is_some()
            {
                return Err(SendError::Unavailable.into());
            }
            let prior = self.read_through(subject, session).await?;
            let marked = self.marked_after(&owner, prior, session).await?;
            let mut rows = items
                .find(scoped)
                .sort(doc! { ORDER_FIELD: -1, ORDER_ID: -1 })
                .collation(Collation::builder().locale("simple").build())
                .session(&mut *session)
                .await?;
            let mut page = Vec::with_capacity(PAGE_SIZE);
            let mut last = None;
            let mut has_next = false;
            let mut unread_count = 0_u64;
            while let Some(row) = rows.next(session).await.transpose()? {
                let id = row.get("_id").cloned().ok_or(SendError::Corrupt)?;
                let stamp = row
                    .get_timestamp(ORDER_FIELD)
                    .map_err(|_| SendError::Corrupt)?;
                let order_id = row
                    .get_str(ORDER_ID)
                    .map_err(|_| SendError::Corrupt)?
                    .to_owned();
                let Some(entry) = self
                    .project_row(owner, &id, row, prior, &marked, now, session)
                    .await?
                else {
                    continue;
                };
                if !entry.read {
                    unread_count = unread_count.checked_add(1).ok_or(SendError::Corrupt)?;
                }
                if before.is_some_and(|before| {
                    !falls_after(
                        &NoticeCommitOrder {
                            seconds: stamp.time,
                            increment: stamp.increment,
                            id: order_id.as_bytes(),
                        },
                        &NoticeCommitOrder {
                            seconds: before.seconds,
                            increment: before.increment,
                            id: before.id.as_bytes(),
                        },
                    )
                }) {
                    continue;
                }
                if page.len() < PAGE_SIZE {
                    page.push(entry);
                    last = Some(PageBoundary {
                        seconds: stamp.time,
                        increment: stamp.increment,
                        id: order_id,
                    });
                } else {
                    has_next = true;
                }
            }
            let mut token = PageToken {
                subject: owner.subject().to_owned(),
                administrator: boundary.administrator,
                personal: boundary.personal,
                before: None,
            };
            let watermark = self.page_tokens.encode(&token)?;
            let next = if has_next {
                token.before = last;
                Some(self.page_tokens.encode(&token)?)
            } else {
                None
            };
            Ok(InboxPage {
                items: page,
                unread_count,
                next,
                watermark: Some(watermark),
            })
        }
    }

    // formal: core — Resolve the exact visible item in the current owner's snapshot. | service::notification_write_admission
    pub fn open<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        id: &'a str,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Option<InboxEntry>, SendError>> + Send + 'a {
        async move {
            let subject = SubjectId::new(owner.subject());
            let mut session = self.transaction().await?;
            let result: Result<_, StoreFailure> = async {
                notification_write_admission(
                    self.authority.standing(&subject, &mut session).await,
                )?;
                if let Some(key) = decode_automatic_id(id)? {
                    let Some(row) = self.automatic_row(owner, &key, &mut session).await? else {
                        return Ok(None);
                    };
                    let prior = self.read_through(&subject, &mut session).await?;
                    let marks = self.marked_after(&owner, prior, &mut session).await?;
                    return self
                        .project_row(
                            owner,
                            &Bson::Document(key),
                            row,
                            prior,
                            &marks,
                            now,
                            &mut session,
                        )
                        .await;
                }
                let Some(row) = self
                    .visible_row(owner, &subject, id, now, &mut session)
                    .await?
                else {
                    return Ok(None);
                };
                let prior = self.read_through(&subject, &mut session).await?;
                let marked = self.marked_after(&owner, prior, &mut session).await?;
                Ok(Some(entry(row, prior.administrator, &marked)))
            }
            .await;
            let _ = session.abort_transaction().await;
            result.map_err(super::service::send_error)
        }
    }

    // formal: core — Use the selected row and authenticated owner, sharing the withdrawal and deletion fences. | service::presentation_claim
    pub fn mark_read<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        id: &'a str,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Option<()>, SendError>> + Send + 'a {
        async move {
            let subject = SubjectId::new(owner.subject());
            let mut session = self.transaction().await?;
            let result: Result<_, StoreFailure> = async {
                notification_write_admission(self.authority.fence(&subject, &mut session).await)?;
                if let Some(key) = decode_automatic_id(id)? {
                    let Some(row) = self.automatic_row(owner, &key, &mut session).await? else {
                        return Ok(None);
                    };
                    let Some(observed) = automatic_item(owner, &key, &row, now)? else {
                        return Ok(None);
                    };
                    if self.authority.automatic_copy(
                        &subject, observed.kind, observed.object, observed.cause, &mut session,
                    ).await?.is_none() {
                        return Ok(None);
                    }
                    let expires_at = row.get_datetime("expires_at").map_err(|_| SendError::Corrupt)?;
                    self.store.read_state.update_one(
                        doc! { "_id": { "subject": owner.subject(), "item": &key } },
                        doc! { "$setOnInsert": { "subject": owner.subject(), "item": &key,
                            "personal_number": observed.number as i64, "expires_at": *expires_at } },
                    ).upsert(true).session(&mut session).await?;
                    return Ok(Some(()));
                }
                let Some(row) = self
                    .visible_row(owner, &subject, id, now, &mut session)
                    .await?
                else {
                    return Ok(None);
                };
                let claimed = self.store.items.update_one(
                    doc! { "_id": &row.id, "withdrawn": false },
                    doc! { "$set": { "presentation_fence": mongodb::bson::oid::ObjectId::new() } },
                ).session(&mut session).await?;
                if !super::service::presentation_claim(claimed.matched_count)? {
                    return Ok(None);
                }
                self.store
                    .read_state
                    .update_one(
                        doc! { "_id": { "subject": owner.subject(), "item": &row.id } },
                        doc! { "$setOnInsert": { "subject": owner.subject(), "position": row.position,
                        "item": &row.id, "expires_at": row.expires_at } },
                    )
                    .upsert(true)
                    .session(&mut session)
                    .await?;
                Ok(Some(()))
            }
            .await;
            finish(session, result).await
        }
    }

    // formal: core — Retry only a confirmed abort with the same authenticated owner and exact original token. | service::send_continuation
    pub fn mark_all_read<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        watermark: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<()>, SendError>> + Send + 'a {
        async move {
            let watermark = self.page_tokens.decode(watermark)?;
            let snapshot = watermark.snapshot();
            let subject = SubjectId::new(owner.subject());
            let mut attempt = 0;
            loop {
                let mut session = self.transaction().await?;
                let observed = match self
                    .mark_all_in_session(owner, &subject, snapshot, &mut session)
                    .await
                {
                    Ok(()) => observe_send_commit((), commit_with(&mut Commit(&mut session)).await),
                    Err(error) => {
                        let _ = session.abort_transaction().await;
                        match error {
                            StoreFailure::Domain(error) => SendObservation::DomainRefusal(error),
                            StoreFailure::Driver(error) if is_confirmed_body_retry(&error) => {
                                SendObservation::ConfirmedRetry
                            }
                            StoreFailure::Driver(_) => SendObservation::FailedBody,
                        }
                    }
                };
                match send_continuation(attempt, observed) {
                    SendContinuation::Complete(()) => return Ok(Some(())),
                    SendContinuation::Retry(next) => attempt = next,
                    SendContinuation::Refused(error) => return Err(error),
                }
            }
        }
    }

    // formal: core — Apply the owner-bound paired maximum and prune the covered sparse marks in the same transaction. | inbox::plan_inbox_read_all_write
    async fn mark_all_in_session(
        &self,
        owner: InboxSubject<'_>,
        subject: &SubjectId,
        snapshot: InboxSnapshot<'_>,
        session: &mut ClientSession,
    ) -> Result<(), StoreFailure> {
        notification_write_admission(self.authority.fence(subject, session).await)?;
        let prior = self.read_through(subject, session).await?;
        let committed = self.committed_positions(subject, session).await?;
        let through =
            plan_inbox_read_all(owner, prior, snapshot, committed).ok_or(SendError::Invalid)?;
        let write = plan_inbox_read_all_write(owner, through).ok_or(SendError::Corrupt)?;
        let mut maxima = Document::new();
        let sparse = write.streams.map(|stream| {
            maxima.insert(stream.through_field, stream.through);
            doc! { (stream.sparse_field): { "$lte": stream.through } }
        });
        self.store
            .read_state
            .update_one(
                doc! { "_id": { "subject": write.subject } },
                doc! { "$max": maxima, "$setOnInsert": { "subject": write.subject } },
            )
            .upsert(true)
            .session(&mut *session)
            .await?;
        self.store
            .read_state
            .delete_many(doc! {
                "subject": write.subject, "item": { "$exists": true }, "$or": sparse.to_vec(),
            })
            .session(session)
            .await?;
        Ok(())
    }

    // formal: core — Route the exact authenticated class to its independent presentation slot. | inbox::InboxSubject::class
    pub fn present<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        id: &'a str,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Option<i64>, SendError>> + Send + 'a {
        async move {
            if let Some(key) = decode_automatic_id(id)? {
                return self.present_automatic(owner, id, &key, now).await;
            }
            self.store
                .present_admin_item(&SubjectId::new(owner.subject()), owner.class(), id, now)
                .await
        }
    }

    // formal: core — Record the first presentation of the live automatic cause for the verified class. | rules::plan_admin_presentation_write
    async fn present_automatic(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        key: &Document,
        now: i64,
    ) -> Result<Option<i64>, SendError> {
        let subject = SubjectId::new(owner.subject());
        let mut session = self.transaction().await?;
        let result: Result<_, StoreFailure> = async {
            notification_write_admission(self.authority.fence(&subject, &mut session).await)?;
            let Some(row) = self.automatic_row(owner, key, &mut session).await? else {
                return Ok(None);
            };
            let Some(observed) = automatic_item(owner, key, &row, now)? else {
                return Ok(None);
            };
            if self
                .authority
                .automatic_copy(
                    &subject,
                    observed.kind,
                    observed.object,
                    observed.cause,
                    &mut session,
                )
                .await?
                .is_none()
            {
                return Ok(None);
            }
            let Some(write) = plan_admin_presentation_write(
                observed.visibility,
                id,
                id,
                owner.subject(),
                None,
                now,
                owner.class(),
            ) else {
                return Ok(None);
            };
            let receipt = self
                .store
                .receipts
                .find_one_and_update(
                    doc! { "recipient": write.recipient, "cause": write.cause,
                    "channel": write.channel, "credential_class": write.credential_class },
                    doc! { "$setOnInsert": {
                        "first_presented_at": DateTime::from_millis(write.first_at_millis),
                        "expires_at": DateTime::from_millis(write.expires_at_millis),
                    }},
                )
                .upsert(write.receipt_upsert)
                .return_document(mongodb::options::ReturnDocument::After)
                .session(&mut session)
                .await?;
            Ok(super::service::retained_presentation_time(
                receipt.and_then(|row| {
                    row.get_datetime("first_presented_at")
                        .ok()
                        .map(|at| at.timestamp_millis())
                }),
            )?)
        }
        .await;
        finish(session, result).await
    }

    // formal: core — Open the standard snapshot session for inbox operations. | cma_kit_mongo::session::start_snapshot_transaction
    async fn transaction(&self) -> Result<ClientSession, SendError> {
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(|_| SendError::Unavailable)?;
        start_snapshot_transaction(&mut session)
            .await
            .map_err(|_| SendError::Unavailable)?;
        Ok(session)
    }

    // formal: core — Verify exact item identity and live audience against the observed directory record. | inbox::plan_inbox_item
    fn visible_row<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        subject: &'a SubjectId,
        id: &'a str,
        now: i64,
        session: &'a mut ClientSession,
    ) -> impl std::future::Future<Output = Result<Option<AdminItem>, StoreFailure>> + Send + 'a
    {
        async move {
            let Some(id) = super::service::presentation_item_id(id) else {
                return Ok(None);
            };
            let Some(row) = self
                .store
                .items
                .find_one(doc! { "_id": id })
                .session(&mut *session)
                .await?
            else {
                return Ok(None);
            };
            let audience = retained_item_audience(
                row.audience
                    .get_str("kind")
                    .map_err(|_| SendError::Corrupt)?,
                row.audience.get_str("value").ok(),
                row.audience.get_i64("value").ok(),
            )
            .ok_or(SendError::Corrupt)?;
            let visibility = Visibility {
                audience,
                withdrawn: row.withdrawn,
                expires_at: row.expires_at.timestamp_millis(),
            };
            let registration =
                match crate::rules::presentation_registration(visibility, subject, now) {
                    Some(subject) => self.authority.registration(subject, session).await?,
                    None => None,
                };
            let item = InboxItem {
                id: &row.id,
                position: u64::try_from(row.position).map_err(|_| SendError::Corrupt)?,
                visibility,
            };
            let visible =
                plan_inbox_item(owner, item, id, observed_registration(&registration), now)
                    .is_some();
            Ok(visible.then_some(row))
        }
    }

    // formal: core — Observe both committed allocator values in the same inbox snapshot. | service::plan_notification_position
    async fn committed_positions(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<InboxPositions, StoreFailure> {
        let plan = plan_notification_position();
        let administrator = self
            .store
            .allocator
            .find_one(doc! { "_id": plan.row_id })
            .session(&mut *session)
            .await?;
        let personal = self
            .store
            .read_state
            .find_one(doc! { "_id": { "kind": "personal_allocator", "subject": subject.as_str() } })
            .session(&mut *session)
            .await?;
        Ok(InboxPositions {
            administrator: read_position(administrator.as_ref(), plan.position_field)?,
            personal: read_position(personal.as_ref(), "personal_number")?,
        })
    }

    // formal: core — Read both retained marks from the same authenticated owner row. | MongoDB codec | The primary key binds the subject and the position decoder preserves both stored integers. | inbox::observed_inbox_position
    async fn read_through(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<InboxPositions, StoreFailure> {
        let row = self
            .store
            .read_state
            .find_one(doc! { "_id": { "subject": subject.as_str() } })
            .session(session)
            .await?;
        Ok(InboxPositions {
            administrator: read_position(row.as_ref(), "read_through")?,
            personal: read_position(
                row.as_ref()
                    .filter(|row| row.contains_key("personal_read_through")),
                "personal_read_through",
            )?,
        })
    }

    // formal: core — Select the exact BSON key and recipient in the borrowed session. | MongoDB query | The query uses the authenticated recipient and the original composite key and requires the stored order field. | inbox::InboxSubject::subject
    async fn automatic_row(
        &self,
        owner: InboxSubject<'_>,
        key: &Document,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, StoreFailure> {
        Ok(self
            .store
            .items
            .clone_with_type::<Document>()
            .find_one(doc! {
                "_id": key, "recipient": owner.subject(), ORDER_FIELD: { "$exists": true },
            })
            .session(session)
            .await?)
    }

    // formal: core — Read the original owner's sparse marks in the two position ranges. | inbox::plan_inbox_read_all_write
    async fn marked_after(
        &self,
        owner: &InboxSubject<'_>,
        prior: InboxPositions,
        session: &mut ClientSession,
    ) -> Result<Vec<Bson>, StoreFailure> {
        let write = plan_inbox_read_all_write(*owner, prior).ok_or(SendError::Corrupt)?;
        let sparse = write.streams.map(|stream| {
            doc! { (stream.sparse_field): { "$gt": stream.through } }
        });
        let mut rows = self
            .store
            .read_state
            .find(doc! {
                "subject": write.subject, "item": { "$exists": true },
                "$or": sparse.to_vec(),
            })
            .projection(doc! { "item": 1 })
            .session(&mut *session)
            .await?;
        let mut marks = Vec::new();
        while let Some(row) = rows.next(session).await.transpose()? {
            marks.push(row.get("item").cloned().ok_or(SendError::Corrupt)?);
        }
        Ok(marks)
    }

    // formal: core — Project a retained item using the read boundary for its actual stream. | inbox::inbox_unread
    async fn project_row(
        &self,
        owner: InboxSubject<'_>,
        id: &Bson,
        row: Document,
        prior: InboxPositions,
        marked: &[Bson],
        now: i64,
        session: &mut ClientSession,
    ) -> Result<Option<InboxEntry>, StoreFailure> {
        if let Bson::Document(key) = id {
            let Some(observed) = automatic_item(owner, key, &row, now)? else {
                return Ok(None);
            };
            let Some((text, link)) = self
                .authority
                .automatic_copy(
                    &SubjectId::new(owner.subject()),
                    observed.kind,
                    observed.object,
                    observed.cause,
                    session,
                )
                .await?
            else {
                return Ok(None);
            };
            return Ok(Some(InboxEntry {
                id: automatic_id(key)?,
                text,
                link,
                read: !inbox_unread(prior.personal, observed.number, marked.contains(id)),
            }));
        }
        let row: AdminItem =
            bson::deserialize_from_document(row).map_err(|_| SendError::Corrupt)?;
        Ok(Some(entry(row, prior.administrator, marked)))
    }
}

// formal: core — Decode the BSON sequence before converting it to the proved unsigned position. | inbox::observed_inbox_position
fn read_position(row: Option<&Document>, field: &str) -> Result<u64, SendError> {
    let observed = row
        .map(|row| row.get_i64(field))
        .transpose()
        .map_err(|_| SendError::Corrupt)?;
    crate::inbox::observed_inbox_position(observed).ok_or(SendError::Corrupt)
}

// formal: no decision — Borrow the retained directory observation.
fn observed_registration(value: &Option<(String, i64)>) -> Option<Registration<'_>> {
    value.as_ref().map(|(subject, first_seen_at)| Registration {
        subject,
        first_seen_at: *first_seen_at,
    })
}

// formal: core — Encode the exact authenticated audience branches and logical expiry in the query. | inbox::plan_inbox_selection
fn selection_filter(selection: InboxSelection<'_>) -> Document {
    let mut audience =
        vec![doc! { "audience.kind": "direct", "audience.value": selection.subject }];
    if let Some(first_seen) = selection.broadcast_since {
        audience
            .push(doc! { "audience.kind": "broadcast", "audience.value": { "$gte": first_seen } });
    }
    doc! { "$or": audience, "withdrawn": false, "expires_at": { "$gt": DateTime::from_millis(selection.now) },
    "position": { "$gt": 0_i64 } }
}

// formal: core — Derive read state from the retained position and its exact sparse mark. | inbox::inbox_unread
fn entry(row: AdminItem, read_through: u64, marked: &[Bson]) -> InboxEntry {
    let read = !inbox_unread(
        read_through,
        row.position as u64,
        marked.contains(&Bson::String(row.id.clone())),
    );
    InboxEntry {
        id: row.id,
        text: row.text,
        read,
        link: row.link,
    }
}

// formal: core — Commit only an observed write result and preserve the driver's confirmed outcome. | cma_kit_mongo::transactions::commit_with
async fn finish<T>(
    mut session: ClientSession,
    result: Result<Option<T>, StoreFailure>,
) -> Result<Option<T>, SendError> {
    match result {
        Ok(Some(value)) => match commit_with(&mut Commit(&mut session)).await {
            CommitResolution::Committed => Ok(Some(value)),
            _ => Err(SendError::Unavailable),
        },
        other => {
            let _ = session.abort_transaction().await;
            other.map_err(super::service::send_error)
        }
    }
}

struct AutomaticItem<'a> {
    kind: &'a str,
    object: &'a str,
    cause: &'a Bson,
    number: u64,
    visibility: Visibility<'a>,
}

// formal: core — Require the same stored recipient and positive personal number. | inbox::plan_inbox_item
fn automatic_item<'a>(
    owner: InboxSubject<'_>,
    key: &'a Document,
    row: &'a Document,
    now: i64,
) -> Result<Option<AutomaticItem<'a>>, SendError> {
    let recipient = row.get_str("recipient").map_err(|_| SendError::Corrupt)?;
    let number = row
        .get_i64("personal_number")
        .map_err(|_| SendError::Corrupt)?;
    let expiry = row
        .get_datetime("expires_at")
        .map_err(|_| SendError::Corrupt)?;
    let visibility = Visibility {
        audience: Audience::Direct(recipient),
        withdrawn: false,
        expires_at: expiry.timestamp_millis(),
    };
    let number = u64::try_from(number).map_err(|_| SendError::Corrupt)?;
    if plan_inbox_item(
        owner,
        InboxItem {
            id: recipient,
            position: number,
            visibility,
        },
        recipient,
        None,
        now,
    )
    .is_none()
    {
        return Ok(None);
    }
    Ok(Some(AutomaticItem {
        kind: key.get_str("kind").map_err(|_| SendError::Corrupt)?,
        object: key.get_str("object").map_err(|_| SendError::Corrupt)?,
        cause: key.get("cause").ok_or(SendError::Corrupt)?,
        number,
        visibility,
    }))
}

// formal: core — Encode the exact composite item key with a distinct public namespace. | BSON and Base64 codec | Borrow the original composite key and use the library encoders without rewriting its fields. | inbox::automatic_inbox_id_allowed
pub(super) fn automatic_id(key: &Document) -> Result<String, SendError> {
    let bytes = bson::serialize_to_vec(key).map_err(|_| SendError::Corrupt)?;
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    if !automatic_inbox_id_allowed(encoded.len(), &encoded, None) {
        return Err(SendError::Corrupt);
    }
    Ok(format!("{AUTOMATIC_PREFIX}{encoded}"))
}

// formal: core — Decode the canonical public ID into its original BSON key. | BSON and Base64 codec | Compare the original wire value with the exact round trip after bounded decoding. | inbox::automatic_inbox_id_allowed
fn decode_automatic_id(id: &str) -> Result<Option<Document>, SendError> {
    let Some(encoded) = id.strip_prefix(AUTOMATIC_PREFIX) else {
        return Ok(None);
    };
    if !automatic_inbox_id_allowed(encoded.len(), id, None) {
        return Err(SendError::Invalid);
    }
    let value = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| SendError::Invalid)?;
    let key: Document = bson::deserialize_from_slice(&value).map_err(|_| SendError::Invalid)?;
    if !automatic_inbox_id_allowed(encoded.len(), id, Some(&automatic_id(&key)?)) {
        return Err(SendError::Invalid);
    }
    Ok(Some(key))
}
