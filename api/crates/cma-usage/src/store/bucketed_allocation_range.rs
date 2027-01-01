//! Exact daily totals and bounded prepared inputs for partial UTC days.
use crate::{
    allocation_bucket_read_rules::{
        bucket_cold_read, bucket_delta_request, bucket_followup_read, bucket_projection_source,
        bucket_read_admission, bucket_read_slice, BucketProjectionSource,
    },
    allocation_buckets::{read_bucket_page, COLLECTION},
    allocation_cold_range::Prepared,
    allocation_operation,
    allocation_rollup_source::AllocationLedgerSource,
    sandbox_metrics::{MetricsError, Range, Result},
    sandbox_usage::SandboxUsage,
    ALLOCATION_DB_DEADLINE,
};
use mongodb::ClientSession;
use std::collections::BTreeMap;

impl AllocationLedgerSource<'_> {
    // formal: core — Use the proved bucket admission and select the original snapshot, retained and ledger reads in order. | allocation_bucket_read_rules::bucket_read_admission
    pub async fn bucketed_allocation_range<Timer>(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
        enabled: bool,
        start_read: impl Fn(&'static str) -> Result<Timer>,
        trace_cache_read: impl FnOnce(usize, u64, usize, u128),
    ) -> Result<Prepared> {
        bucket_read_admission(enabled)?;
        let _timer = start_read("allocation_rollups")?;
        let started = std::time::Instant::now();
        let cached = allocation_operation(read_bucket_page(
            self.store.collection(COLLECTION),
            session,
            states,
            range,
            ALLOCATION_DB_DEADLINE,
        ))
        .await?;
        let cache_us = started.elapsed().as_micros();
        metrics::histogram!("cma_usage_allocation_bucket_read_seconds", "phase" => "cache")
            .record(started.elapsed().as_secs_f64());
        trace_cache_read(states.len(), range.seconds(), cached.len(), cache_us);
        // A newly admitted long-range cohort has no daily bucket records yet.
        // Daily fallbacks would probe the ledger for every slice, and a dense
        // day would put the entire cohort on one cursor. The cold-range reader
        // reads bounded groups of Sandboxes and reuses the events across slices.
        if bucket_cold_read(cached.len()) {
            if let Some(prepared) = self
                .cold_allocation_range(session, states, range, &start_read)
                .await?
            {
                return Ok(prepared);
            }
        }
        let mut out = BTreeMap::new();
        let mut from = range.from;
        while from < range.to {
            let (day, selected) = bucket_read_slice(from, range.to);
            let mut values = BTreeMap::new();
            let mut missing = Vec::new();
            let mut changed = Vec::new();
            let mut deltas = Vec::new();
            for state in states {
                let id = state.sandbox_id.to_string();
                let Some(bucket) = cached.get(&(id.clone(), day)) else {
                    missing.push(state.clone());
                    continue;
                };
                let total = bucket.total();
                match bucket_projection_source(
                    bucket.validate_source(state),
                    selected,
                    total.range,
                    total.projection.continuity.is_some(),
                )? {
                    BucketProjectionSource::Direct => {
                        values.insert(id, total.projection.clone());
                        continue;
                    }
                    BucketProjectionSource::Boundary => {
                        if let Some(projection) = bucket.project_boundary(state, selected)? {
                            values.insert(id, projection);
                            continue;
                        }
                    }
                    BucketProjectionSource::Seek => (),
                }
                let prior = bucket.delta_revision(state, selected)?;
                if let Some(delta) =
                    bucket_delta_request(state.sandbox_id.as_str(), state.revision, prior)
                {
                    changed.push(state);
                    deltas.push(delta);
                } else {
                    missing.push(state.clone());
                }
            }
            let cached_hits = values.len();
            let mut delta_hits = 0;
            if bucket_followup_read(deltas.len()) {
                let mut appended = self
                    .allocation_events_after(session, &deltas, selected)
                    .await?;
                for state in changed {
                    let id = state.sandbox_id.to_string();
                    let bucket = cached
                        .get(&(id.clone(), day))
                        .ok_or(MetricsError::Unavailable)?;
                    match bucket.project_delta(
                        state,
                        &appended.remove(&id).unwrap_or_default(),
                        selected,
                    )? {
                        Some(projection) => {
                            values.insert(id, projection);
                            delta_hits += 1;
                        }
                        None => missing.push(state.clone()),
                    }
                }
                metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "delta")
                    .increment(delta_hits);
            }
            metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "hit")
                .increment(cached_hits as u64);
            metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "raw_fallback").increment(missing.len() as u64);
            if bucket_followup_read(missing.len()) {
                // Do not sum/subtract floating point hourly slices: that changes
                // the original event order and can hide cross-hour corruption.
                values.extend(
                    self.allocation_periods(session, &missing, selected, || {
                        start_read("allocation_rollups")
                    })
                    .await?,
                );
            }
            out.insert(from, values);
            from = selected.to;
        }
        Ok(out)
    }
}
