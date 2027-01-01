//! Strict allocation ledger reads for foreground fallback and background buckets.

use crate::{
    allocation_operation,
    allocation_read_rules::{
        allocation_event_batch_limit, allocation_read_admission, allocation_read_query,
        allocation_revision_bounds, allocation_revision_seek, AllocationReadAdmission,
        AllocationReadPath,
    },
    raw_allocation_event::{self, RawAllocationError},
    sandbox_metrics::{MetricsError, Range, Result},
    sandbox_usage::UsageEvent,
    unavailable, ReportingStore, ALLOCATION_DB_DEADLINE,
};
use mongodb::{
    bson::{doc, Document, RawDocument},
    ClientSession,
};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

pub struct AllocationDelta<'a> {
    pub sandbox_id: &'a str,
    pub after_revision: u64,
    pub through_revision: u64,
}

pub struct AllocationLedgerSource<'a> {
    pub store: &'a ReportingStore,
    pub collection_name: &'a str,
    pub schema_version: i64,
    pub decode_unavailable: fn(RawAllocationError) -> MetricsError,
}

impl AllocationLedgerSource<'_> {
    // formal: core — Admit the original IDs and overlap range before a borrowed MongoDB session reads them. | allocation_read_rules::allocation_read_admission
    pub async fn allocation_events(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        self.allocation_events_in(session, ids, range, AllocationReadPath::Overlap)
            .await
    }

    // formal: core — Admit the original IDs and exact-start slice before the MongoDB read. | allocation_read_rules::allocation_read_admission
    pub async fn allocation_slice_events(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        self.allocation_events_in(session, ids, range, AllocationReadPath::SnapshotSlice)
            .await
    }

    // formal: core — Admit the exact range and count before opening a MongoDB cursor. | allocation_read_rules::allocation_read_admission
    async fn allocation_events_in(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
        path: AllocationReadPath,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        match allocation_read_admission(path, ids.len(), range) {
            AllocationReadAdmission::Busy => return Err(MetricsError::Busy),
            AllocationReadAdmission::Empty => return Ok(BTreeMap::new()),
            AllocationReadAdmission::Read => {}
        }
        self.read_allocation_events(session, doc! {"sandbox_id":{"$in":ids}}, range, path)
            .await
    }

    // formal: core — Issue a MongoDB seek for each admitted signed open-closed revision interval. | allocation_read_rules::allocation_revision_bounds
    pub async fn allocation_events_after(
        &self,
        session: &mut ClientSession,
        deltas: &[AllocationDelta<'_>],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        let path = AllocationReadPath::RevisionSeek;
        match allocation_read_admission(path, deltas.len(), range) {
            AllocationReadAdmission::Busy => return Err(MetricsError::Busy),
            AllocationReadAdmission::Empty => return Ok(BTreeMap::new()),
            AllocationReadAdmission::Read => {}
        }
        let mut clauses = Vec::with_capacity(deltas.len());
        for delta in deltas {
            let (after, through) =
                allocation_revision_bounds(delta.after_revision, delta.through_revision)
                    .ok_or(MetricsError::Unavailable)?;
            clauses
                .push(doc! {"sandbox_id":delta.sandbox_id,"revision":{"$gt":after,"$lte":through}});
        }
        self.read_allocation_events(session, doc! {"$or":clauses}, range, path)
            .await
    }

    // formal: core — Use the established MongoDB wall budget and return Busy for the size cap. | allocation_read_rules::allocation_read_query
    async fn read_allocation_events(
        &self,
        session: &mut ClientSession,
        filter: Document,
        range: Range,
        path: AllocationReadPath,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        allocation_operation(self.read_allocation_events_inner(session, filter, range, path))
            .await?
            .ok_or(MetricsError::Busy)
    }

    // formal: core — Start the application timer only for an admitted nonempty cold range, then keep the MongoDB cap result. | allocation_read_rules::allocation_read_admission
    pub async fn allocation_range_events<Timer>(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
        start_timer: impl FnOnce() -> Result<Timer>,
    ) -> Result<Option<BTreeMap<String, Vec<UsageEvent>>>> {
        let path = AllocationReadPath::ColdRange;
        match allocation_read_admission(path, ids.len(), range) {
            AllocationReadAdmission::Busy => return Err(MetricsError::Busy),
            AllocationReadAdmission::Empty => return Ok(Some(BTreeMap::new())),
            AllocationReadAdmission::Read => {}
        }
        let _timer = start_timer()?;
        allocation_operation(self.read_allocation_events_inner(
            session,
            doc! {"sandbox_id":{"$in":ids}},
            range,
            path,
        ))
        .await
    }

    // formal: core — Keep the original MongoDB session, index direction, row bounds and timeout on the admitted plan. | allocation_read_rules::allocation_read_query
    async fn read_allocation_events_inner(
        &self,
        session: &mut ClientSession,
        filter: Document,
        range: Range,
        path: AllocationReadPath,
    ) -> Result<Option<BTreeMap<String, Vec<UsageEvent>>>> {
        let (filter, revision_seek) = allocation_filter(filter, range, path);
        let collection = self.store.collection(self.collection_name);
        let find = collection.find(filter);
        let find = if revision_seek {
            find.sort(doc! {"sandbox_id":1,"revision":1})
        } else {
            find
        };
        let mut cursor = find
            .batch_size(2_000)
            .max_time(ALLOCATION_DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut events = EventBatch::new(self.schema_version, self.decode_unavailable);
        while cursor.advance(&mut *session).await.map_err(unavailable)? {
            if !events.push(cursor.current())? {
                return Ok(None);
            }
        }
        Ok(Some(events.finish(path)))
    }
}

// formal: core — Encode the proved time bounds and preserve the caller's revision or Sandbox filter. | allocation_read_rules::allocation_read_query
fn allocation_filter(
    mut filter: Document,
    range: Range,
    path: AllocationReadPath,
) -> (Document, bool) {
    let query = allocation_read_query(path, range);
    filter.insert("started_at", doc! {"$lt":query.to});
    if query.include_exact_start {
        // Retain zero rows at the exact start for a possible range join.
        filter.insert("ended_at", doc! {"$gte":query.from});
        filter.insert(
            "$and",
            vec![doc! {"$or":[
                {"ended_at":{"$gt":query.from}},
                {"started_at":query.from,"ended_at":query.from},
            ]}],
        );
    } else {
        filter.insert("ended_at", doc! {"$gt":query.from});
    }

    (filter, query.revision_seek)
}

struct EventBatch {
    events: BTreeMap<String, Vec<UsageEvent>>,
    count: usize,
    bytes: usize,
    schema_version: i64,
    decode_unavailable: fn(RawAllocationError) -> MetricsError,
}

impl EventBatch {
    // formal: no decision — Store the real schema, original error renderer and empty event buffers.
    fn new(
        schema_version: i64,
        decode_unavailable: fn(RawAllocationError) -> MetricsError,
    ) -> Self {
        Self {
            events: BTreeMap::new(),
            count: 0,
            bytes: 0,
            schema_version,
            decode_unavailable,
        }
    }

    // formal: core — Enforce the exact row and byte cap before reading any additional BSON. | allocation_read_rules::allocation_event_batch_limit
    fn push(&mut self, document: &RawDocument) -> Result<bool> {
        let next = allocation_event_batch_limit(self.count, self.bytes, document.as_bytes().len());
        self.count = next.count;
        self.bytes = next.bytes;
        if !next.admitted {
            return Ok(false);
        }
        let event = raw_allocation_event::read(document, self.schema_version)
            .map_err(self.decode_unavailable)?;
        self.events
            .entry(event.sandbox_id.to_string())
            .or_default()
            .push(event);
        Ok(true)
    }

    // formal: core — Sort locally exactly when the proved read path leaves the MongoDB cursor unsorted. | allocation_read_rules::allocation_revision_seek
    fn finish(mut self, path: AllocationReadPath) -> BTreeMap<String, Vec<UsageEvent>> {
        if !allocation_revision_seek(path) {
            for events in self.events.values_mut() {
                events.sort_unstable_by_key(|event| event.revision);
            }
        }
        self.events
    }
}
