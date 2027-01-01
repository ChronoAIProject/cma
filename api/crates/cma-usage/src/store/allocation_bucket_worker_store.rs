//! Maintain retained daily allocation projections using the original usage snapshot.
use crate::{
    allocation_bucket_lease_rules::PAGE_SIZE,
    allocation_bucket_publication_store::{
        claim_allocation_buckets, publish_allocation_buckets, AllocationBucketTransaction, Lease,
        Progress,
    },
    allocation_bucket_schema_plan::Lane,
    allocation_bucket_worker_rules::{
        worker_advance, worker_cache, worker_check_boundary, worker_count_rows, worker_page,
        worker_page_limit, worker_progress, worker_retry, worker_source_range, worker_start,
        worker_state_seek, worker_window, SavedProgress, WorkerAdvance, WorkerPageEnd, WorkerStart,
    },
    allocation_buckets::{build_covered, DayBucket, COLLECTION},
    allocation_rollup_source::AllocationLedgerSource,
    pool::DB_DEADLINE,
    sandbox_metrics::{Range, Result},
    sandbox_usage::SandboxUsage,
    unavailable, ALLOCATION_STATES,
};
use mongodb::bson::{doc, Document};

pub trait AllocationBucketWorkerPorts: AllocationBucketTransaction {
    fn check_circuit(&self) -> Result<()>;
    fn read_state(&self, document: &Document) -> Result<SandboxUsage>;
}

#[derive(Default)]
pub struct Maintenance {
    pub claimed: bool,
    pub states: usize,
    pub source_rows: usize,
    pub reused: usize,
    pub written: usize,
    pub pass_complete: bool,
}

// formal: core — Check the original application circuit only on the enabled path, before the MongoDB lease claim. | allocation_bucket_worker_rules::worker_start
pub async fn maintain_allocation_buckets(
    ledger: &AllocationLedgerSource<'_>,
    ports: &impl AllocationBucketWorkerPorts,
    enabled: bool,
    lane: Lane,
) -> Result<Maintenance> {
    match worker_start(enabled) {
        WorkerStart::LeaveIdle => return Ok(Maintenance::default()),
        WorkerStart::CheckCircuit => ports.check_circuit()?,
    }
    let Some(lease) = claim_allocation_buckets(ledger.store, lane).await? else {
        return Ok(Maintenance::default());
    };
    let progress = Progress::select(&lease)?;
    let oldest_day = worker_window(lane, lease.at).oldest_day;
    let range = Range {
        from: progress.day,
        to: progress.cutoff,
    };
    let Some(source_range) = worker_source_range(range) else {
        let next = next_progress(
            &progress,
            lease.lane,
            oldest_day,
            None,
            WorkerPageEnd::Exhausted,
        );
        publish_allocation_buckets(ledger.store, ports, &lease, &[], &next).await?;
        return Ok(Maintenance {
            claimed: true,
            pass_complete: next.pass_complete,
            ..Maintenance::default()
        });
    };
    let mut page_size = PAGE_SIZE;
    loop {
        let result = maintain_page(
            ledger,
            ports,
            &lease,
            &progress,
            oldest_day,
            source_range,
            page_size,
        )
        .await;
        let Err(error) = result else {
            return result;
        };
        // Busy arises before publication writes. Shrink under the same lease
        // without dropping a member or changing the recorded progress.
        let Some(next_size) = worker_retry(page_size, &error) else {
            return Err(error);
        };
        page_size = next_size;
    }
}

impl Progress {
    // formal: core — Apply the exact policy to projected BSON progress and resume the original record on acceptance. | allocation_bucket_worker_rules::worker_progress
    fn select(lease: &Lease) -> Result<Self> {
        let window = worker_window(lease.lane, lease.at);
        let saved = lease.progress.as_ref();
        let candidate = saved.map(|saved| SavedProgress {
            range: Range {
                from: saved.day,
                to: saved.cutoff,
            },
            after: saved.after.as_deref().map(str::as_bytes),
            complete: saved.pass_complete,
        });
        let resume = worker_progress(lease.lane, &window, candidate)?;
        if let (true, Some(saved)) = (resume, saved) {
            return Ok(saved.clone());
        }
        Ok(Self {
            day: window.newest.from,
            // The first UTC hour still needs boundary inputs. The raw projector's
            // explicit tail fields mark its speculative total.
            cutoff: window.newest.to,
            after: None,
            pass_complete: false,
        })
    }
}

// formal: core — Apply the checked page transition to the existing cursor, prior UTC day or terminal BSON progress. | allocation_bucket_worker_rules::worker_advance
fn next_progress(
    progress: &Progress,
    lane: Lane,
    oldest_day: u64,
    last: Option<String>,
    page_end: WorkerPageEnd,
) -> Progress {
    match worker_advance(lane, progress.day, oldest_day, page_end) {
        WorkerAdvance::KeepPage => Progress {
            after: last,
            ..progress.clone()
        },
        WorkerAdvance::PriorDay(range) => Progress {
            day: range.from,
            cutoff: range.to,
            after: None,
            pass_complete: false,
        },
        WorkerAdvance::Complete => Progress {
            after: None,
            pass_complete: true,
            ..progress.clone()
        },
    }
}

// formal: core — Read the bounded state page on one MongoDB snapshot and honor the proved lookahead before publication. | allocation_bucket_worker_rules::worker_page
async fn maintain_page(
    ledger: &AllocationLedgerSource<'_>,
    ports: &impl AllocationBucketWorkerPorts,
    lease: &Lease,
    progress: &Progress,
    oldest_day: u64,
    source_range: Range,
    page_size: i64,
) -> Result<Maintenance> {
    let store = ledger.store;
    let range = Range {
        from: progress.day,
        to: progress.cutoff,
    };
    let mut result = Maintenance {
        claimed: true,
        ..Maintenance::default()
    };
    let mut snapshot = store.snapshot().await?;
    let page = worker_state_seek(progress.after.as_deref());
    let (limit, batch_size) = worker_page_limit(page_size);
    let mut filter = Document::new();
    if let Some(after) = page.after {
        let mut lower = Document::new();
        lower.insert(page.exclusive, after);
        filter.insert(page.field, lower);
    }
    let mut order = Document::new();
    order.insert(page.field, page.ascending);
    let mut cursor = store
        .collection(ALLOCATION_STATES)
        .find(filter)
        .sort(order)
        .limit(limit)
        .batch_size(batch_size)
        .max_time(DB_DEADLINE)
        .session(&mut snapshot)
        .await
        .map_err(unavailable)?;
    let mut states = Vec::new();
    while let Some(document) = cursor
        .next(&mut snapshot)
        .await
        .transpose()
        .map_err(unavailable)?
    {
        states.push(ports.read_state(&document)?);
    }
    let (length, page_end) = worker_page(page_size, states.len(), progress.after.is_some());
    states.truncate(length);
    let last = states.last().map(|state| state.sandbox_id.to_string());
    result.states = states.len();
    let mut missing = Vec::new();
    for state in &states {
        // Keep pre-creation projections so long ranges do not rescan an empty ledger.
        let key = format!("{}:{}", state.sandbox_id, progress.day);
        let cached = store
            .collection(COLLECTION)
            .find_one(doc! {"_id": key})
            .max_time(DB_DEADLINE)
            .session(&mut snapshot)
            .await
            .map_err(unavailable)?;
        if let Some(cached) = cached {
            let bucket = DayBucket::read(&cached)?;
            let check = worker_check_boundary(
                bucket.validate_source(state),
                cached.get_i32("projection_version").ok(),
                bucket.total().range.to,
                range.to,
            )?;
            let prepared = check.then(|| bucket.boundary_prepared(state));
            if worker_cache(
                prepared,
                (bucket.revision(), bucket.last_observed_at()),
                (state.revision, state.last_observed_at),
            )? {
                result.reused += 1;
                continue;
            }
        }
        missing.push(state);
    }
    let ids: Vec<_> = missing
        .iter()
        .map(|state| state.sandbox_id.as_str())
        .collect();
    let events = ledger
        .allocation_slice_events(&mut snapshot, &ids, source_range)
        .await?;
    // Each event is inserted once after the bounded EventBatch admission.
    result.source_rows = events.values().map(Vec::len).fold(0, worker_count_rows);
    let buckets = missing
        .into_iter()
        .map(|state| {
            build_covered(
                state,
                events
                    .get(state.sandbox_id.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                range,
                source_range.to,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    result.written = buckets.len();
    let next = next_progress(progress, lease.lane, oldest_day, last, page_end);
    result.pass_complete = next.pass_complete;
    publish_allocation_buckets(store, ports, lease, &buckets, &next).await?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::allocation_bucket_publication_store as publication;
    use crate::allocation_buckets::{DAY, HOUR};

    fn lease(progress: Progress) -> publication::Lease {
        publication::Lease {
            lane: Lane::Live,
            holder: "test".into(),
            generation: 1,
            at: 100 * DAY + 6 * HOUR,
            progress: Some(progress),
        }
    }

    #[test]
    fn live_resume_keeps_cutoff_until_finished_and_prioritizes_the_new_day() {
        let mut lease = lease(Progress {
            day: 100 * DAY,
            cutoff: 100 * DAY + 5 * HOUR,
            after: Some("sandbox".into()),
            pass_complete: false,
        });
        let resumed = Progress::select(&lease).unwrap();
        assert_eq!(resumed.cutoff, 100 * DAY + 5 * HOUR);
        assert_eq!(resumed.after.as_deref(), Some("sandbox"));
        lease.progress.as_mut().unwrap().pass_complete = true;
        let refreshed = Progress::select(&lease).unwrap();
        assert_eq!(refreshed.cutoff, 100 * DAY + 6 * HOUR);
        assert!(refreshed.after.is_none());
        lease.progress.as_mut().unwrap().pass_complete = false;
        lease.at += DAY;
        let tomorrow = Progress::select(&lease).unwrap();
        assert_eq!(tomorrow.day, 101 * DAY);
        assert!(tomorrow.after.is_none());
    }

    #[test]
    fn malformed_durable_progress_refuses_before_scanning_or_overflow() {
        let mut lease = lease(Progress {
            day: u64::MAX / DAY * DAY,
            cutoff: u64::MAX,
            after: None,
            pass_complete: false,
        });
        assert!(Progress::select(&lease).is_err());
        lease.progress = Some(Progress {
            day: 100 * DAY,
            cutoff: 100 * DAY + 1,
            after: None,
            pass_complete: false,
        });
        assert!(Progress::select(&lease).is_err());
    }
}
