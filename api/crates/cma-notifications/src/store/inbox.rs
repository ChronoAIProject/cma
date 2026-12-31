use std::sync::Arc;

use cma_kit_mongo::{
    session::start_snapshot_transaction,
    transactions::{commit_with, CommitResolution},
};
use cma_types::SubjectId;
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession, Database,
};
use serde::Serialize;

use super::{AdminItem, Commit, InboxAuthority, MongoInbox, MongoNotifications, StoreFailure};
use crate::{
    inbox::{
        inbox_unread, plan_inbox_item, plan_inbox_read_through, plan_inbox_selection, InboxItem,
        InboxSelection, InboxSubject,
    },
    rules::{retained_item_audience, InboxWatermark, Registration, Visibility},
    service::{
        notification_write_admission, plan_notification_position, NotificationLink, SendError,
    },
};

const PAGE_SIZE: usize = 25;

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
    // formal: core — Bind the same directory and account authority to the owned notification handles. | super::MongoNotifications::new
    pub fn new(database: &Database, authority: Arc<dyn InboxAuthority>) -> Self {
        Self {
            store: MongoNotifications::new(database, authority.clone()),
            authority,
        }
    }

    // formal: core — Read the authorized snapshot, execute the inbox selection and project exact read state. | crate::inbox::plan_inbox_selection
    pub fn list<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        cursor: Option<&'a str>,
        now: i64,
    ) -> impl std::future::Future<Output = Result<InboxPage, SendError>> + Send + 'a {
        async move {
            let cursor = cursor.map(cursor_position).transpose()?;
            let subject = SubjectId::new(owner.subject());
            let mut session = self.transaction().await?;
            let result = self
                .list_in_session(owner, &subject, cursor, now, &mut session)
                .await;
            let _ = session.abort_transaction().await;
            result.map_err(super::service::send_error)
        }
    }

    // formal: core — Apply one retained subject, registration and read boundary to all three Mongo queries. | crate::inbox::plan_inbox_selection
    fn list_in_session<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        subject: &'a SubjectId,
        cursor: Option<(&'a str, i64)>,
        now: i64,
        session: &'a mut ClientSession,
    ) -> impl std::future::Future<Output = Result<InboxPage, StoreFailure>> + Send + 'a {
        async move {
            notification_write_admission(self.authority.standing(subject, session).await)?;
            let registration = self.authority.registration(subject, session).await?;
            let selection =
                plan_inbox_selection(owner, observed_registration(&registration), now, cursor)
                    .ok_or(SendError::Invalid)?;
            let base = selection_filter(selection);
            let prior = self.read_through(subject, session).await?;
            let marked = self.marked_after(subject, prior, session).await?;
            let mut unread = base.clone();
            unread.insert("position", doc! { "$gt": prior as i64 });
            if !marked.is_empty() {
                unread.insert("_id", doc! { "$nin": &marked });
            }
            let unread_count = self
                .store
                .items
                .count_documents(unread)
                .session(&mut *session)
                .await?;
            let mut page = base;
            if let Some(before) = selection.before {
                page.insert("position", doc! { "$gt": 0_i64, "$lt": before });
            }
            let mut rows = self
                .store
                .items
                .find(page)
                .sort(doc! { "position": -1 })
                .limit((PAGE_SIZE + 1) as i64)
                .session(&mut *session)
                .await?;
            let mut items = Vec::with_capacity(PAGE_SIZE);
            let mut last = 0;
            while items.len() < PAGE_SIZE {
                let Some(row) = rows.next(session).await.transpose()? else {
                    break;
                };
                last = row.position;
                items.push(entry(row, prior, &marked));
            }
            let next = rows
                .next(session)
                .await
                .transpose()?
                .map(|_| format!("{}:{last}", owner.subject()));
            let committed = self.committed_position(session).await?;
            Ok(InboxPage {
                items,
                unread_count,
                next,
                watermark: Some(format!("{}:{committed}", owner.subject())),
            })
        }
    }

    // formal: core — Resolve the exact visible item in the current owner's snapshot. | crate::inbox::plan_inbox_item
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
                let Some(row) = self
                    .visible_row(owner, &subject, id, now, &mut session)
                    .await?
                else {
                    return Ok(None);
                };
                let prior = self.read_through(&subject, &mut session).await?;
                let marked = self.marked_after(&subject, prior, &mut session).await?;
                Ok(Some(entry(row, prior, &marked)))
            }
            .await;
            let _ = session.abort_transaction().await;
            result.map_err(super::service::send_error)
        }
    }

    // formal: core — Use the selected row and authenticated owner, sharing the withdrawal and deletion fences. | crate::inbox::plan_inbox_item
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

    // formal: core — Apply the owner-bound monotonic read fence and prune only its covered sparse marks. | crate::inbox::plan_inbox_read_through
    pub fn mark_all_read<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        watermark: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<()>, SendError>> + Send + 'a {
        async move {
            let (watermark_owner, position) = cursor_position(watermark)?;
            let subject = SubjectId::new(owner.subject());
            let mut session = self.transaction().await?;
            let result: Result<_, StoreFailure> = async {
                notification_write_admission(self.authority.fence(&subject, &mut session).await)?;
                let prior = self.read_through(&subject, &mut session).await?;
                let committed = self.committed_position(&mut session).await?;
                let boundary = plan_inbox_read_through(
                    owner, prior, InboxWatermark { subject: watermark_owner, position: position as u64 }, committed,
                ).ok_or(SendError::Invalid)?;
                self.store.read_state.update_one(
                    doc! { "_id": { "subject": owner.subject() } },
                    doc! { "$max": { "read_through": boundary as i64 },
                        "$setOnInsert": { "subject": owner.subject() } },
                ).upsert(true).session(&mut session).await?;
                self.store.read_state.delete_many(doc! {
                    "subject": owner.subject(), "position": { "$lte": boundary as i64 }, "item": { "$exists": true },
                }).session(&mut session).await?;
                Ok(Some(()))
            }.await;
            finish(session, result).await
        }
    }

    // formal: core — Route the exact authenticated class to its independent presentation slot. | super::MongoNotifications::present_admin_item
    pub fn present<'a>(
        &'a self,
        owner: InboxSubject<'a>,
        id: &'a str,
        now: i64,
    ) -> impl std::future::Future<Output = Result<Option<i64>, SendError>> + Send + 'a {
        async move {
            self.store
                .present_admin_item(&SubjectId::new(owner.subject()), owner.class(), id, now)
                .await
        }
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

    // formal: core — Verify exact item identity and live audience against the observed directory record. | crate::inbox::plan_inbox_item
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

    // formal: core — Read the same allocation record used to issue a new position. | super::service::plan_notification_position
    async fn committed_position(&self, session: &mut ClientSession) -> Result<u64, StoreFailure> {
        let plan = plan_notification_position();
        let row = self
            .store
            .allocator
            .find_one(doc! { "_id": plan.row_id })
            .session(session)
            .await?;
        let value = row
            .as_ref()
            .map(|row| row.get_i64(plan.position_field))
            .transpose()
            .map_err(|_| SendError::Corrupt)?;
        Ok(u64::try_from(value.unwrap_or(0)).map_err(|_| SendError::Corrupt)?)
    }

    // formal: core — Read only the authenticated owner's retained read-through row. | crate::inbox::plan_inbox_read_through
    async fn read_through(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<u64, StoreFailure> {
        let row = self
            .store
            .read_state
            .find_one(doc! { "_id": { "subject": subject.as_str() } })
            .session(session)
            .await?;
        let value = row
            .as_ref()
            .map(|row| row.get_i64("read_through"))
            .transpose()
            .map_err(|_| SendError::Corrupt)?;
        Ok(u64::try_from(value.unwrap_or(0)).map_err(|_| SendError::Corrupt)?)
    }

    // formal: core — Observe the exact owner's still-uncovered sparse read marks. | crate::inbox::inbox_unread
    async fn marked_after(
        &self,
        subject: &SubjectId,
        prior: u64,
        session: &mut ClientSession,
    ) -> Result<Vec<String>, StoreFailure> {
        let mut rows = self.store.read_state.find(doc! {
            "subject": subject.as_str(), "position": { "$gt": prior as i64 }, "item": { "$exists": true },
        }).projection(doc! { "item": 1 }).session(&mut *session).await?;
        let mut marks = Vec::new();
        while let Some(row) = rows.next(session).await.transpose()? {
            marks.push(
                row.get_str("item")
                    .map_err(|_| SendError::Corrupt)?
                    .to_owned(),
            );
        }
        Ok(marks)
    }
}

// formal: core — Decode the scoped cursor before the selection or read-through rule checks its owner and position. | crate::inbox::plan_inbox_selection
fn cursor_position(value: &str) -> Result<(&str, i64), SendError> {
    let (owner, position) = value.rsplit_once(':').ok_or(SendError::Invalid)?;
    let position = position.parse::<u64>().map_err(|_| SendError::Invalid)?;
    Ok((
        owner,
        i64::try_from(position).map_err(|_| SendError::Invalid)?,
    ))
}

// formal: no decision — Borrow the retained directory observation.
fn observed_registration(value: &Option<(String, i64)>) -> Option<Registration<'_>> {
    value.as_ref().map(|(subject, first_seen_at)| Registration {
        subject,
        first_seen_at: *first_seen_at,
    })
}

// formal: core — Encode the exact authenticated audience branches and logical expiry in the query. | crate::inbox::plan_inbox_selection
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

// formal: core — Derive read state from the retained position and its exact sparse mark. | crate::inbox::inbox_unread
fn entry(row: AdminItem, read_through: u64, marked: &[String]) -> InboxEntry {
    let read = !inbox_unread(read_through, row.position as u64, marked.contains(&row.id));
    InboxEntry {
        id: row.id,
        text: row.text,
        read,
        link: row.link,
    }
}

// formal: core — Commit only an observed write result and preserve the driver's confirmed outcome. | super::service::plan_presentation_completion
async fn finish(
    mut session: ClientSession,
    result: Result<Option<()>, StoreFailure>,
) -> Result<Option<()>, SendError> {
    match result {
        Ok(Some(())) => match commit_with(&mut Commit(&mut session)).await {
            CommitResolution::Committed => Ok(Some(())),
            _ => Err(SendError::Unavailable),
        },
        other => {
            let _ = session.abort_transaction().await;
            other.map_err(super::service::send_error)
        }
    }
}
