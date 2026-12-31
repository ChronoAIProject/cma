//! MongoDB persistence for secret-safe activity records.

use std::time::Duration;

use cma_kit_mongo::{majority_collection, transactions::driver_code};
use cma_types::{Page, StoreError};
use futures_util::TryStreamExt as _;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::Hint,
    Collection, Database,
};
use serde::{Deserialize, Serialize};

use crate::activity::{
    ActivityAction, ActivityChannel, ActivityId, ActivityOutcome, ActivityQuery, ActivityRecord,
    ActivitySummary, ACTIVITY_OUTCOME_UNCONFIRMED,
};
use crate::activity_service::ActivityStore;
use crate::rules::{activity_query_index, confirmed_activity_duplicate_batch, ActivityQueryIndex};

use super::{recorded_range_bound, recorded_range_start, ActivityPageItem};

pub const ACTIVITY: &str = "activity";
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVITY_SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityDoc<T = ActivityRecord> {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    recorded_at: DateTime,
    record: T,
}

impl ActivityDoc {
    pub fn from_record(record: &ActivityRecord) -> Self {
        Self::from_record_at(record, DateTime::now())
    }

    pub fn from_record_at(record: &ActivityRecord, recorded_at: DateTime) -> Self {
        Self {
            id: record.id.0.clone(),
            document_schema_version: ACTIVITY_SCHEMA_VERSION,
            recorded_at,
            record: record.clone(),
        }
    }
}

impl<T> ActivityDoc<T> {
    fn cursor(&self) -> String {
        format!("{}:{}", self.recorded_at.timestamp_millis(), self.id)
    }

    fn into_page_item(mut self) -> Result<T, StoreError>
    where
        T: ActivityPageItem,
    {
        let recorded_at = self
            .recorded_at
            .try_to_rfc3339_string()
            .map_err(|_| StoreError::Malformed("invalid Activity recorded time".into()))?;
        self.record.set_recorded_at(recorded_at);
        Ok(self.record)
    }
}

/// Durable activity adapter with bounded, cursor-based reads.
pub struct MongoActivityStore {
    entries: Collection<ActivityDoc>,
    retention: Duration,
    global_page_index_ready: bool,
    audit_page_index: Option<(&'static str, Document)>,
}

impl MongoActivityStore {
    /// Bind a majority collection using the indexes observed during startup.
    pub fn bind(
        database: &Database,
        retention: Duration,
        global_page_index_ready: bool,
        audit_page_index: Option<(&'static str, Document)>,
    ) -> Self {
        Self {
            entries: majority_collection(database, ACTIVITY),
            retention,
            global_page_index_ready,
            audit_page_index,
        }
    }
}

#[async_trait::async_trait]
impl ActivityStore for MongoActivityStore {
    fn retention_policy(&self) -> Option<Duration> {
        Some(self.retention)
    }

    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.entries
            .insert_one(ActivityDoc::from_record(record))
            .await
            .map_err(|error| write_failure("append", error))?;
        Ok(())
    }

    async fn reserve_attempts(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        if records.is_empty() {
            return Ok(());
        }
        self.entries
            .insert_many(records.iter().map(ActivityDoc::from_record))
            .ordered(false)
            .await
            .map(|_| ())
            .map_err(|error| write_failure("reserve", error))
    }

    // formal: core — Apply the point read's exact schema rule to the present MongoDB row. | rules::activity_stored_readback
    async fn attempt(&self, id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
        self.entries
            .find_one(doc! {"_id": &id.0})
            .await
            .map_err(|_| StoreError::Unavailable("activity lookup unavailable".into()))?
            .map(|entry| {
                require_current(entry.document_schema_version)?;
                Ok(entry.record)
            })
            .transpose()
    }

    // formal: core — Accept only current batch rows whose envelope and record identities match. | rules::activity_stored_readback
    async fn attempts(&self, ids: &[ActivityId]) -> Result<Vec<ActivityRecord>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let keys: Vec<_> = ids.iter().map(|id| id.0.as_str()).collect();
        let mut cursor = self
            .entries
            .find(doc! {"_id": {"$in": keys}})
            .await
            .map_err(|_| StoreError::Unavailable("activity lookup unavailable".into()))?;
        let mut records = Vec::with_capacity(ids.len());
        while let Some(entry) = cursor
            .try_next()
            .await
            .map_err(|_| StoreError::Unavailable("activity lookup unavailable".into()))?
        {
            if crate::rules::activity_stored_readback(
                entry.document_schema_version,
                Some((&entry.id, &entry.record.id.0)),
            ) {
                records.push(entry.record);
            }
        }
        Ok(records)
    }

    // formal: core — Preserve the original pending attempt and require the actual actor after encoding the metadata. | rules::activity_pending_write_values
    async fn identify_attempt(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        let mut filter = open_attempt(&record.id);
        filter.insert("record.actor", Bson::Null);
        let metadata = mongodb::bson::serialize_to_bson(&record.detail)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let target = mongodb::bson::serialize_to_bson(&record.target)
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let actor =
            crate::rules::require_bound_profile(record.actor.as_ref(), "missing audit actor")
                .map_err(|error| StoreError::Malformed(error.into()))?;
        self.update_attempt(
            filter,
            doc! {
                "record.actor": actor.as_str(),
                "record.detail": metadata,
                "record.target": target,
            },
        )
        .await
    }

    // formal: core — Persist the original terminal disposition under the proved pending-attempt filter. | rules::activity_pending_write_values
    async fn finish_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
    ) -> Result<(), StoreError> {
        self.update_attempt(open_attempt(id), disposition(outcome, status, None)?)
            .await
    }

    // formal: core — Persist the original disposition and elapsed milliseconds under the proved pending-attempt filter. | rules::activity_pending_write_values
    async fn finish_timed_attempt(
        &self,
        id: &ActivityId,
        outcome: &ActivityOutcome,
        status: u16,
        duration: Duration,
    ) -> Result<(), StoreError> {
        self.update_attempt(
            open_attempt(id),
            disposition(outcome, status, Some(duration))?,
        )
        .await
    }

    async fn append_many(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        if records.is_empty() {
            return Ok(());
        }
        match self
            .entries
            .insert_many(records.iter().map(ActivityDoc::from_record))
            .ordered(false)
            .await
        {
            Ok(_) => Ok(()),
            Err(error) if duplicate_batch(&error) => Ok(()),
            Err(error) => Err(write_failure("batch", error)),
        }
    }

    async fn list(&self, query: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        self.read_page(query, None).await
    }

    async fn list_summaries(
        &self,
        query: &ActivityQuery,
    ) -> Result<Page<ActivitySummary>, StoreError> {
        self.read_page(query, Some(summary_projection(query.requests_only)))
            .await
    }
}

// formal: core — Encode the proved pending Activity attempt and the original schema representation. | rules::activity_pending_write_values
pub fn open_attempt(id: &ActivityId) -> Document {
    let guard = crate::rules::activity_pending_write_values(&id.0, ACTIVITY_OUTCOME_UNCONFIRMED);
    doc! {
        "_id": guard.id,
        "record.outcome.status": guard.status,
        "document_schema_version": guard.schema,
        "$expr": {"$in": [{"$type": "$document_schema_version"}, guard.schema_types.to_vec()]},
        "record.outcome.code": guard.code,
    }
}

// formal: core — Encode the original outcome and exact duration in the retained BSON fields. | rules::activity_duration_millis
fn disposition(
    outcome: &ActivityOutcome,
    status: u16,
    duration: Option<Duration>,
) -> Result<Document, StoreError> {
    let outcome = mongodb::bson::serialize_to_bson(outcome)
        .map_err(|error| StoreError::Malformed(error.to_string()))?;
    let mut update = doc! {
        "record.outcome": outcome,
        "record.detail.http_status": status.to_string(),
    };
    if let Some(duration) = duration {
        update.insert(
            "record.detail.duration_ms",
            crate::rules::activity_duration_millis(duration.as_secs(), duration.subsec_nanos())
                .to_string(),
        );
    }
    Ok(update)
}

fn summary_projection(requests_only: bool) -> Document {
    let mut projection = doc! {"_id":1,"document_schema_version":1,"recorded_at":1,
    "record.id":1,"record.at":1,"record.actor":1,"record.action":1,
    "record.outcome":1,"record.detail.activity_channel":1,
    "record.detail.request_method":1,"record.detail.request_route":1,
    "record.detail.http_status":1,"record.detail.duration_ms":1};
    if !requests_only {
        projection.extend(doc! {"record.target":1,"record.detail.request_id":1,
        "record.detail.credential_kind":1,"record.detail.actor_scope":1});
    }
    projection
}

impl MongoActivityStore {
    // formal: core — Count only an exact one-row MongoDB match as a confirmed update. | rules::settings_fence_matched
    async fn update_attempt(&self, filter: Document, update: Document) -> Result<(), StoreError> {
        let result = self
            .entries
            .update_one(filter, doc! {"$set": update})
            .await
            .map_err(|error| write_failure("update", error))?;
        if crate::rules::settings_fence_matched(result.matched_count) {
            Ok(())
        } else {
            Err(StoreError::Unavailable(
                "activity attempt is absent or settled".into(),
            ))
        }
    }

    async fn read_page<T: ActivityPageItem>(
        &self,
        query: &ActivityQuery,
        projection: Option<Document>,
    ) -> Result<Page<T>, StoreError> {
        let started = std::time::Instant::now();
        let view = if projection.is_some() {
            "summary"
        } else {
            "full"
        };
        let result = self.read_page_inner(query, projection).await;
        metrics::histogram!("cma_activity_read_seconds", "view" => view,
            "outcome" => if result.is_ok() { "completed" } else { "error" })
        .record(started.elapsed().as_secs_f64());
        result
    }

    async fn read_page_inner<T: ActivityPageItem>(
        &self,
        query: &ActivityQuery,
        projection: Option<Document>,
    ) -> Result<Page<T>, StoreError> {
        query
            .validate()
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        let index = activity_query_index(
            query.exclude_successful_reads,
            query.actor.is_some(),
            query.action.is_some(),
            self.audit_page_index.is_some(),
            self.global_page_index_ready,
        );
        let audit_index = self
            .audit_page_index
            .as_ref()
            .filter(|_| index == ActivityQueryIndex::Audit);
        let use_audit_index = audit_index.is_some();
        let use_global_index = index == ActivityQueryIndex::Global;
        let mut clauses = Vec::<Document>::new();
        if let Some(actor) = &query.actor {
            clauses.push(doc! { "record.actor": actor.as_str() });
        }
        if query.requests_only {
            clauses.push(doc! {
                "record.detail.request_method": {"$in": ["GET","HEAD","POST","PUT","PATCH","DELETE"]},
                "record.detail.request_route": {"$type": "string"},
            });
        }
        if let Some(action) = query.action {
            clauses.push(doc! { "record.action": action_bson(action)? });
        }
        if let Some(result) = query.result {
            clauses.push(doc! { "record.outcome.status": result.as_str() });
        }
        if let Some(channel) = query.channel {
            if channel == ActivityChannel::Unknown {
                clauses.push(
                    doc! { "record.detail.activity_channel": { "$in": ["unknown", Bson::Null] } },
                );
            } else {
                clauses.push(doc! { "record.detail.activity_channel": channel.as_str() });
            }
        }
        let (from, before) = query
            .recorded_bounds_ms()
            .map_err(|error| StoreError::Malformed(error.to_string()))?;
        if from
            .zip(before)
            .is_some_and(|(from, before)| from >= before)
        {
            return Ok(Page::new(Vec::new(), None));
        }
        if from.is_some() || before.is_some() {
            let mut range = Document::new();
            if let Some(from) = from {
                range.insert("$gte", DateTime::from_millis(from));
            }
            if let Some(before) = before {
                range.insert("$lt", DateTime::from_millis(before));
            }
            clauses.push(doc! { "recorded_at": range });
        }
        if let Some((_, filter)) = audit_index {
            clauses.push(filter.clone());
        } else if query.exclude_successful_reads {
            let reads = [
                ActivityAction::Read,
                ActivityAction::List,
                ActivityAction::GatewayRecordRead,
            ]
            .into_iter()
            .map(action_bson)
            .collect::<Result<Vec<_>, _>>()?;
            clauses.push(doc! {
                "$nor": [{
                    "record.action": { "$in": reads },
                    "record.outcome.status": "succeeded",
                }],
            });
        }
        let boundary = query.cursor.as_deref().map(decode_cursor).transpose()?;
        if boundary
            .zip(from)
            .is_some_and(|((at, _), from)| at.timestamp_millis() < from)
        {
            return Ok(Page::new(Vec::new(), None));
        }
        if let Some((recorded_at, id)) = boundary.filter(|_| use_global_index) {
            // MongoDB's min bound is inclusive on the two-key global index.
            // Exclude only the exact cursor tuple to keep pagination exclusive.
            clauses.push(doc! { "$nor": [{ "recorded_at": recorded_at, "_id": id }] });
        } else if let Some((recorded_at, id)) = boundary.filter(|_| !use_audit_index) {
            clauses.push(doc! {
                "$or": [
                    { "recorded_at": { "$lt": recorded_at } },
                    { "recorded_at": recorded_at, "_id": { "$lt": id } },
                ]
            });
        }
        let filter = match clauses.len() {
            0 => doc! {},
            1 => clauses.pop().expect("one clause exists"),
            _ => doc! { "$and": clauses },
        };
        let fetch = i64::from(query.limit.saturating_add(1));
        let entries = self.entries.clone_with_type::<ActivityDoc<T>>();
        let sort = doc! { "recorded_at": -1, "_id": -1 };
        let find = entries
            .find(filter)
            .with_options(
                mongodb::options::FindOptions::builder()
                    .projection(projection)
                    .batch_size(query.limit + 1)
                    .max_time(Duration::from_secs(5))
                    .build(),
            )
            .sort(sort.clone())
            .limit(fetch);
        let find = if let Some((name, _)) = audit_index {
            find.hint(Hint::Name((*name).into()))
        } else if use_global_index {
            find.hint(Hint::Keys(sort))
        } else {
            find
        };
        // MongoDB can leave a hinted partial-$or index unbounded despite the
        // time predicates. Bound both ends explicitly, including the first page.
        let find = if use_audit_index || use_global_index {
            let find = match recorded_range_start(boundary, before, use_audit_index) {
                Some(start) => find.min(start),
                None => find,
            };
            match from {
                Some(from) => find.max(recorded_range_bound(from, use_audit_index)),
                None => find,
            }
        } else {
            find
        };
        let mut cursor = find
            .await
            .map_err(|error| StoreError::Unavailable(format!("read activity: {error}")))?;
        let mut rows = Vec::new();
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|error| StoreError::Unavailable(format!("read activity cursor: {error}")))?
        {
            require_current(row.document_schema_version)?;
            rows.push(row);
        }
        let has_more = rows.len() > query.limit as usize;
        if has_more {
            rows.pop();
        }
        let next_cursor = has_more.then(|| {
            rows.last()
                .expect("a non-empty overfull page has a retained row")
                .cursor()
        });
        Ok(Page::new(
            rows.into_iter()
                .map(ActivityDoc::into_page_item)
                .collect::<Result<_, _>>()?,
            next_cursor,
        ))
    }
}

fn write_failure(operation: &'static str, error: mongodb::error::Error) -> StoreError {
    let driver_code = match error.kind.as_ref() {
        mongodb::error::ErrorKind::InsertMany(batch) => batch
            .write_concern_error
            .as_ref()
            .map(|e| e.code)
            .or_else(|| batch.write_errors.as_ref()?.first().map(|e| e.code)),
        _ => driver_code(&error),
    };
    tracing::warn!(operation, driver_code, "Activity write unconfirmed");
    StoreError::Unavailable("activity write unconfirmed".into())
}

fn duplicate_batch(error: &mongodb::error::Error) -> bool {
    // Unordered retries may contain both already-inserted IDs and new rows.
    // A write-concern error still means majority durability is unconfirmed.
    let mongodb::error::ErrorKind::InsertMany(failure) = error.kind.as_ref() else {
        return false;
    };
    let codes: Vec<_> = failure
        .write_errors
        .iter()
        .flatten()
        .map(|error| error.code)
        .collect();
    confirmed_activity_duplicate_batch(failure.write_concern_error.is_some(), &codes)
}

fn action_bson(action: ActivityAction) -> Result<Bson, StoreError> {
    mongodb::bson::serialize_to_bson(&action)
        .map_err(|error| StoreError::Malformed(format!("activity action: {error}")))
}

// formal: core — Require the exact Activity layout and retain the schema error with its original value. | rules::activity_stored_readback
fn require_current(version: i64) -> Result<(), StoreError> {
    if crate::rules::activity_stored_readback(version, None) {
        Ok(())
    } else {
        Err(StoreError::Malformed(format!(
            "unsupported document schema version {version}"
        )))
    }
}

fn decode_cursor(raw: &str) -> Result<(DateTime, &str), StoreError> {
    let (millis, id) = raw
        .split_once(':')
        .filter(|(_, id)| !id.is_empty())
        .ok_or_else(|| StoreError::Malformed("activity cursor is invalid".into()))?;
    let millis = millis
        .parse::<i64>()
        .map_err(|_| StoreError::Malformed("activity cursor is invalid".into()))?;
    Ok((DateTime::from_millis(millis), id))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod batch_tests;
