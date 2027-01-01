//! Live and snapshot reads of retained Sandbox allocation usage.
use crate::{
    allocation_bucket_worker_rules::worker_state_seek,
    sandbox_usage::{SandboxUsage, UsageEvent, UsageSummary, UsageTotals},
    usage_snapshot_read_rules::{
        usage_cursor_revision, usage_custody, usage_page_admitted, usage_page_lookahead,
        usage_page_retained, usage_recheck, usage_row_identity, usage_snapshot_error,
        usage_state_lookup, usage_summary_quantity, usage_summary_schema, QuantityRefusal,
        SnapshotReadFailure, StoredQuantity, UsageCustody,
    },
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    error::{Error, ErrorKind},
    Collection,
};
use std::time::Duration;

pub enum UsageReadError<E> {
    Driver(Error),
    Decode(E),
    Corrupt(String),
    Unavailable(&'static str),
    InvalidPage,
}

pub struct UsagePage<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

pub struct UsageReadSource<'a, E> {
    pub states: &'a Collection<Document>,
    pub events: &'a Collection<Document>,
    pub read_state: fn(&Document) -> Result<SandboxUsage, E>,
    pub read_event: fn(&Document) -> Result<UsageEvent, E>,
    pub scalar_schema_filter: fn() -> Document,
}

impl<E> UsageReadSource<'_, E> {
    // formal: core — Read one row at the proved original MongoDB state key and apply the existing BSON decoder. | usage_snapshot_read_rules::usage_state_lookup
    pub async fn usage(&self, sandbox_id: &str) -> Result<Option<SandboxUsage>, UsageReadError<E>> {
        let (field, id) = usage_state_lookup(sandbox_id);
        let mut filter = Document::new();
        filter.insert(field, id);
        self.states
            .find_one(filter)
            .await
            .map_err(UsageReadError::Driver)?
            .as_ref()
            .map(self.read_state)
            .transpose()
            .map_err(UsageReadError::Decode)
    }

    // formal: core — Check the original state cursor before reading the MongoDB page with one lookahead. | usage_snapshot_read_rules::usage_page_lookahead
    pub async fn usage_page(
        &self,
        owner: Option<&str>,
        limit: u16,
        cursor: Option<&str>,
    ) -> Result<UsagePage<SandboxUsage>, UsageReadError<E>> {
        let (filter, sort) = state_query(owner, limit, cursor)?;
        let rows = live_rows(self.states, filter, sort, limit).await?;
        project_page(rows, limit, self.read_state, |state| {
            state.sandbox_id.to_string()
        })
    }

    // formal: core — Return the projected page only after the snapshot's actual custody check. | usage_snapshot_read_rules::usage_custody
    pub async fn usage_snapshot_page(
        &self,
        owner: Option<&str>,
        limit: u16,
        cursor: Option<&str>,
        snapshot: Option<Timestamp>,
    ) -> Result<(UsagePage<SandboxUsage>, Timestamp), UsageReadError<E>> {
        let (filter, sort) = state_query(owner, limit, cursor)?;
        let (rows, observed) = snapshot_rows(self.states, filter, sort, limit, snapshot).await?;
        let page = project_page(rows, limit, self.read_state, |state| {
            state.sandbox_id.to_string()
        })?;
        Ok((page, observed))
    }

    // formal: core — Preserve the original MongoDB aggregation and require the actual scalar schema flag before any quantity. | usage_snapshot_read_rules::usage_summary_schema
    pub async fn usage_summary(
        &self,
        owner: Option<&str>,
        as_of: u64,
    ) -> Result<UsageSummary, UsageReadError<E>> {
        let as_of = cma_kit_mongo::signed(as_of, "usage as_of").map_err(UsageReadError::Corrupt)?;
        let delta = doc! { "$max": [0, { "$subtract": [as_of, "$record.last_observed_at"] }] };
        let sum = |total: &str, resource: Bson| {
            doc! { "$sum": { "$add": [
                format!("$record.totals.{total}"), { "$multiply": [resource, delta.clone()] }
            ] } }
        };
        let pipeline = vec![
            doc! { "$match": owner_filter(owner) },
            // Carry incompatibility into the same result as the totals so a
            // concurrent replacement cannot slip between proof and aggregate.
            doc! { "$replaceWith": { "$cond": [
                (self.scalar_schema_filter)(),
                { "document_schema_supported": true, "record": "$record" },
                { "document_schema_supported": false },
            ] } },
            doc! { "$set": {
                "record.allocation.running": { "$cond": [
                    { "$in": ["$record.status", ["failed", "retired"]] }, false, "$record.allocation.running"
                ] },
                "record.allocation.cpu_millis": { "$cond": [
                    { "$in": ["$record.status", ["failed", "retired"]] }, 0, "$record.allocation.cpu_millis"
                ] },
                "record.allocation.memory_mib": { "$cond": [
                    { "$in": ["$record.status", ["failed", "retired"]] }, 0, "$record.allocation.memory_mib"
                ] },
            } },
            doc! { "$group": {
                "_id": Bson::Null, "sandbox_count": { "$sum": 1 },
                "document_schemas_supported": { "$min": "$document_schema_supported" },
                "running_count": { "$sum": { "$cond": ["$record.allocation.running", 1, 0] } },
                "incomplete": { "$sum": { "$cond": ["$record.complete_lifecycle", 0, 1] } },
                "tracking_started_at": { "$min": "$record.tracking_started_at" },
                "uptime_seconds": sum("uptime_seconds", doc! { "$cond": ["$record.allocation.running", 1, 0] }.into()),
                "cpu_millis_seconds": sum("cpu_millis_seconds", "$record.allocation.cpu_millis".into()),
                "memory_mib_seconds": sum("memory_mib_seconds", "$record.allocation.memory_mib".into()),
                "disk_gib_seconds": sum("disk_gib_seconds", "$record.allocation.disk_gib".into()),
            } },
        ];
        let mut cursor = self
            .states
            .aggregate(pipeline)
            .max_time(std::time::Duration::from_secs(10))
            .await
            .map_err(UsageReadError::Driver)?;
        let Some(row) = cursor.try_next().await.map_err(UsageReadError::Driver)? else {
            return Ok(UsageSummary {
                sandbox_count: 0,
                running_count: 0,
                incomplete_lifecycle_count: 0,
                tracking_started_at: None,
                totals: UsageTotals::default(),
            });
        };
        if !usage_summary_schema(row.get_bool("document_schemas_supported").ok()) {
            return Err(UsageReadError::Corrupt(
                "usage summary contains an unsupported document schema version".into(),
            ));
        }
        Ok(UsageSummary {
            sandbox_count: number(&row, "sandbox_count")?,
            running_count: number(&row, "running_count")?,
            incomplete_lifecycle_count: number(&row, "incomplete")?,
            tracking_started_at: Some(number(&row, "tracking_started_at")?),
            totals: UsageTotals {
                uptime_seconds: number(&row, "uptime_seconds")?,
                cpu_millis_seconds: number(&row, "cpu_millis_seconds")?,
                memory_mib_seconds: number(&row, "memory_mib_seconds")?,
                disk_gib_seconds: number(&row, "disk_gib_seconds")?,
            },
        })
    }

    // formal: core — Read the actual Sandbox's bounded event page after the checked positive revision. | usage_snapshot_read_rules::usage_cursor_revision
    pub async fn usage_events(
        &self,
        sandbox_id: &str,
        limit: u16,
        cursor: Option<&str>,
    ) -> Result<UsagePage<UsageEvent>, UsageReadError<E>> {
        let (filter, sort) = event_query(sandbox_id, limit, cursor)?;
        let rows = live_rows(self.events, filter, sort, limit).await?;
        project_page(rows, limit, self.read_event, |event| {
            event.revision.to_string()
        })
    }

    // formal: core — Require the same actual-owner custody check before returning snapshot events and the observed timestamp. | usage_snapshot_read_rules::usage_custody
    pub async fn usage_snapshot_events(
        &self,
        sandbox_id: &str,
        limit: u16,
        cursor: Option<&str>,
        snapshot: Option<Timestamp>,
    ) -> Result<(UsagePage<UsageEvent>, Timestamp), UsageReadError<E>> {
        let (filter, sort) = event_query(sandbox_id, limit, cursor)?;
        let (rows, observed) = snapshot_rows(self.events, filter, sort, limit, snapshot).await?;
        let page = project_page(rows, limit, self.read_event, |event| {
            event.revision.to_string()
        })?;
        Ok((page, observed))
    }
}

// formal: core — Validate the original page, then encode the existing exclusive state seek and owner scope. | usage_snapshot_read_rules::usage_page_admitted
fn state_query<E>(
    owner: Option<&str>,
    limit: u16,
    cursor: Option<&str>,
) -> Result<(Document, Document), UsageReadError<E>> {
    if !usage_page_admitted(limit, cursor.map(str::as_bytes)) {
        return Err(UsageReadError::InvalidPage);
    }
    let mut filter = owner_filter(owner);
    let seek = worker_state_seek(cursor);
    if let Some(after) = seek.after {
        let mut exclusion = Document::new();
        exclusion.insert(seek.exclusive, after);
        filter.insert(seek.field, exclusion);
    }
    let mut sort = Document::new();
    sort.insert(seek.field, seek.ascending);
    Ok((filter, sort))
}

// formal: core — Use the existing signed decimal parser and the proved positive revision condition before reading MongoDB. | usage_snapshot_read_rules::usage_cursor_revision
fn event_query<E>(
    sandbox_id: &str,
    limit: u16,
    cursor: Option<&str>,
) -> Result<(Document, Document), UsageReadError<E>> {
    if !usage_page_admitted(limit, cursor.map(str::as_bytes)) {
        return Err(UsageReadError::InvalidPage);
    }
    let mut filter = doc! { "sandbox_id": sandbox_id };
    if let Some(cursor) = cursor {
        let revision =
            usage_cursor_revision(cursor.parse::<i64>().ok()).ok_or(UsageReadError::InvalidPage)?;
        filter.insert("revision", doc! { "$gt": revision });
    }
    Ok((filter, doc! { "revision": 1 }))
}

// formal: core — Retain the exact original MongoDB lookahead count. | usage_snapshot_read_rules::usage_page_lookahead
async fn live_rows<E>(
    source: &Collection<Document>,
    filter: Document,
    sort: Document,
    limit: u16,
) -> Result<Vec<Document>, UsageReadError<E>> {
    source
        .find(filter)
        .sort(sort)
        .limit(usage_page_lookahead(limit))
        .await
        .map_err(UsageReadError::Driver)?
        .try_collect()
        .await
        .map_err(UsageReadError::Driver)
}

// formal: core — Keep the original MongoDB read, then bind the actual current count to every identity in the returned snapshot and its lookahead. | usage_snapshot_read_rules::usage_custody
async fn snapshot_rows<E>(
    source: &Collection<Document>,
    filter: Document,
    sort: Document,
    limit: u16,
    expected: Option<Timestamp>,
) -> Result<(Vec<Document>, Timestamp), UsageReadError<E>> {
    let collection = cma_kit_mongo::snapshot_collection(source, true);
    let start = source.client().start_session().snapshot(true);
    let mut session = match expected {
        Some(timestamp) => start.snapshot_time(timestamp).await,
        None => start.await,
    }
    .map_err(UsageReadError::Driver)?;
    let map_error = |error: Error| {
        let code = match error.kind.as_ref() {
            ErrorKind::Command(command) => Some(command.code),
            _ => None,
        };
        match usage_snapshot_error(expected.is_some(), code) {
            SnapshotReadFailure::InvalidContinuation => UsageReadError::InvalidPage,
            SnapshotReadFailure::DriverError => UsageReadError::Driver(error),
        }
    };
    let mut cursor = collection
        .find(filter)
        .sort(sort)
        .limit(usage_page_lookahead(limit))
        .max_time(Duration::from_secs(10))
        .session(&mut session)
        .await
        .map_err(map_error)?;
    let rows: Vec<Document> = cursor
        .stream(&mut session)
        .try_collect()
        .await
        .map_err(map_error)?;
    if usage_recheck(rows.len()) {
        let identities = rows
            .iter()
            .map(|row| {
                let pair = usage_row_identity(row.get_str("_id").ok(), row.get_str("owner").ok())
                    .ok_or_else(|| {
                    UsageReadError::Corrupt("invalid usage row identity".into())
                })?;
                Ok(doc! { "_id": pair.id, "owner": pair.owner })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let count = source
            .count_documents(doc! { "$or": identities })
            .max_time(Duration::from_secs(10))
            .await
            .map_err(UsageReadError::Driver)?;
        match usage_custody(expected.is_some(), rows.len() as u64, count) {
            UsageCustody::Present => {}
            UsageCustody::InvalidContinuation => return Err(UsageReadError::InvalidPage),
            UsageCustody::ChangedDuringRead => {
                return Err(UsageReadError::Unavailable(
                    "usage changed while opening its snapshot",
                ));
            }
        }
    }
    let observed = session.snapshot_time().ok_or(UsageReadError::Unavailable(
        "usage read did not establish a snapshot",
    ))?;
    Ok((rows, observed))
}

// formal: core — Decode the full MongoDB page before applying the proved lookahead and choosing the last retained key. | usage_snapshot_read_rules::usage_page_retained
fn project_page<T, E>(
    rows: Vec<Document>,
    limit: u16,
    read: fn(&Document) -> Result<T, E>,
    key: impl FnOnce(&T) -> String,
) -> Result<UsagePage<T>, UsageReadError<E>> {
    let mut items = rows
        .iter()
        .map(read)
        .collect::<Result<Vec<_>, _>>()
        .map_err(UsageReadError::Decode)?;
    let (retain, has_more) = usage_page_retained(items.len(), limit);
    items.truncate(retain);
    let next = if has_more {
        items.last().map(key)
    } else {
        None
    };
    Ok(UsagePage { items, next })
}

// formal: core — Encode the actual owner scope with the proved inclusive query identity. | usage_snapshot_read_rules::usage_owner_scope
fn owner_filter(owner: Option<&str>) -> Document {
    let mut filter = Document::new();
    if let Some((field, subject)) = crate::usage_snapshot_read_rules::usage_owner_scope(owner) {
        filter.insert(field, subject);
    }
    filter
}

// formal: core — Decode the actual BSON quantity tag and use the checked sign and magnitude. | usage_snapshot_read_rules::usage_summary_quantity
fn number<E>(document: &Document, key: &str) -> Result<u64, UsageReadError<E>> {
    let quantity = match document.get(key) {
        Some(Bson::Int32(value)) => StoredQuantity::Signed32(*value),
        Some(Bson::Int64(value)) => StoredQuantity::Signed64(*value),
        _ => StoredQuantity::Other,
    };
    match usage_summary_quantity(quantity) {
        Ok(value) => Ok(value),
        Err(QuantityRefusal::InvalidType) => Err(UsageReadError::Corrupt(format!(
            "invalid usage quantity: {key}"
        ))),
        Err(QuantityRefusal::Negative) => Err(UsageReadError::Corrupt(format!(
            "negative usage quantity: {key}"
        ))),
    }
}
