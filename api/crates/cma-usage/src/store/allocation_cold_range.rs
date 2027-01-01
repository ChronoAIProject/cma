//! Request-local reuse of a completely cold legacy allocation range.
use crate::{
    allocation_operation,
    allocation_rollup_source::AllocationLedgerSource,
    cold_allocation_rules::{
        cold_allocation_admission, cold_allocation_cache_outcome, cold_allocation_cache_write,
        cold_allocation_day, cold_allocation_event, cold_allocation_group_missing,
        cold_allocation_output, cold_allocation_slices, ColdAllocationAdmission,
        ColdAllocationCacheOutcome, ColdAllocationCacheWrite, ColdAllocationOutput,
    },
    cold_allocation_telemetry::ColdAllocationPhases as Phases,
    sandbox_metrics::{allocation, MetricsError, Range, Result},
    sandbox_usage::{SandboxUsage, UsageEvent},
    transaction_scope, unavailable,
    usage_rollups::{cache_update, match_cached_rollup, COLLECTION},
    ALLOCATION_DB_DEADLINE,
};
use mongodb::{bson::doc, ClientSession};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

#[cfg(test)]
mod tests;

pub type Prepared = BTreeMap<u64, BTreeMap<String, allocation::Projection>>;

impl AllocationLedgerSource<'_> {
    // formal: core — Admit the actual state count and range before the original MongoDB cache read and bounded preparation. | cold_allocation_rules::cold_allocation_admission
    pub async fn cold_allocation_range<Timer>(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
        start_read: impl Fn(&'static str) -> Result<Timer>,
    ) -> Result<Option<Prepared>> {
        match cold_allocation_admission(states.len(), range) {
            ColdAllocationAdmission::Busy => return Err(MetricsError::Busy),
            ColdAllocationAdmission::Decline => return Ok(None),
            ColdAllocationAdmission::Prepare => {}
        }
        let _timer = start_read("allocation_cold_range")?;
        let mut phases = Phases::default();
        let slices = cold_allocation_slices(range);
        let ids: Vec<_> = states.iter().map(|s| s.sandbox_id.as_str()).collect();
        let days: Vec<_> = slices.iter().map(|r| cold_allocation_day(r.from)).collect();
        let began = Instant::now();
        let mut cursor = allocation_operation(async {
            self.store
                .collection(COLLECTION)
                .find(doc! {"sandbox_id":{"$in":&ids},"day":{"$in":&days}})
                .max_time(ALLOCATION_DB_DEADLINE)
                .session(&mut *session)
                .await
                .map_err(unavailable)
        })
        .await?;
        let cached_result = allocation_operation(async {
            let mut prepared = Prepared::new();
            let mut cached = BTreeSet::new();
            let mut budget = OutputBudget::default();
            loop {
                if !cursor.advance(&mut *session).await.map_err(unavailable)? {
                    break;
                }
                let document = cursor.deserialize_current().map_err(unavailable)?;
                let Some((slice, state, projection)) =
                    match_cached_rollup(&document, states, &slices)?
                else {
                    continue;
                };
                if !budget.admit(state, slice, &projection)? {
                    phases.outcome = "output_cap";
                    return Ok(None);
                }
                prepared
                    .entry(slice.from)
                    .or_default()
                    .insert(state.sandbox_id.to_string(), projection);
                cached.insert((slice.from, state.sandbox_id.to_string()));
            }
            Ok(Some((prepared, cached, budget)))
        })
        .await?;
        phases.cache_precheck = began.elapsed();
        let Some((mut prepared, cached, mut budget)) = cached_result else {
            return Ok(None);
        };

        let retained = |slice: Range, state: &SandboxUsage| {
            cached.get(&(slice.from, state.sandbox_id.to_string()))
        };
        for group in states.chunks(8) {
            let group_slices: Vec<_> = slices
                .iter()
                .copied()
                .filter(|slice| {
                    let presence: Vec<_> = group
                        .iter()
                        .map(|state| retained(*slice, state).is_some())
                        .collect();
                    cold_allocation_group_missing(&presence)
                })
                .collect();
            if group_slices.is_empty() {
                continue;
            }
            let group_states: Vec<_> = group
                .iter()
                .filter(|state| {
                    let presence: Vec<_> = group_slices
                        .iter()
                        .map(|slice| retained(*slice, state).is_some())
                        .collect();
                    cold_allocation_group_missing(&presence)
                })
                .cloned()
                .collect();
            let ids: Vec<_> = group_states.iter().map(|s| s.sandbox_id.as_str()).collect();
            let began = Instant::now();
            let events = self
                .allocation_range_events(session, &ids, range, || {
                    start_read("allocation_cold_range_raw")
                })
                .await?;
            phases.raw += began.elapsed();
            phases.groups += 1;
            let Some(events) = events else {
                phases.outcome = "raw_cap";
                return Ok(None);
            };
            phases.events += events.values().map(Vec::len).sum::<usize>();
            let began = Instant::now();
            if !prepare_group_missing(
                &mut prepared,
                &mut budget,
                &group_states,
                &events,
                &group_slices,
                &cached,
            )? {
                phases.outcome = "output_cap";
                return Ok(None);
            }
            phases.projection += began.elapsed();
            // All raw histories for this group are released before the next.
        }
        // No cache writes or caller-visible map precede full validation/caps.
        let began = Instant::now();
        for slice in &slices {
            let _timer = start_read("allocation_cold_range_cache_write")?;
            let Some(projections) = prepared.get(&slice.from) else {
                return Err(MetricsError::Unavailable);
            };
            let mut updates = Vec::new();
            for state in states {
                match cold_allocation_cache_write(
                    retained(*slice, state),
                    projections.get(state.sandbox_id.as_str()),
                ) {
                    ColdAllocationCacheWrite::Keep => {}
                    ColdAllocationCacheWrite::Missing => return Err(MetricsError::Unavailable),
                    ColdAllocationCacheWrite::Publish(projection) => {
                        updates.push(cache_update(state, *slice, projection)?);
                    }
                }
            }
            if !updates.is_empty() {
                allocation_operation(async {
                    self.store
                        .bulk_updates_with_deadline(
                            COLLECTION,
                            updates,
                            None,
                            ALLOCATION_DB_DEADLINE,
                        )
                        .await
                        .map_err(transaction_scope::into_domain)
                })
                .await?;
            }
        }
        phases.cache_write = began.elapsed();
        phases.outcome =
            match cold_allocation_cache_outcome(cached.len(), states.len(), slices.len()) {
                ColdAllocationCacheOutcome::Prepared => "prepared",
                ColdAllocationCacheOutcome::Reused => "cache_reused",
                ColdAllocationCacheOutcome::Repaired => "cache_repaired",
            };
        Ok(Some(prepared))
    }
}

#[derive(Default)]
struct OutputBudget {
    expectations: usize,
    bytes: usize,
}

impl OutputBudget {
    // formal: core — Check the actual accumulated expectations before encoding, then check the actual BSON byte count. | cold_allocation_rules::cold_allocation_output
    fn admit(
        &mut self,
        state: &SandboxUsage,
        range: Range,
        projection: &allocation::Projection,
    ) -> Result<bool> {
        // Bound both variable-sized expectations and serialized cache output.
        // At most 31 * 200 projections/identity strings can be retained.
        let (expectations, admitted) = cold_allocation_output(
            ColdAllocationOutput::Expectations,
            self.expectations,
            projection.expectations.len(),
        );
        self.expectations = expectations;
        if !admitted {
            return Ok(false);
        }
        let update = cache_update(state, range, projection)?;
        let bytes = mongodb::bson::serialize_to_vec(&update)
            .map_err(unavailable)?
            .len();
        let (bytes, admitted) =
            cold_allocation_output(ColdAllocationOutput::Bytes, self.bytes, bytes);
        self.bytes = bytes;
        Ok(admitted)
    }
}

// formal: core — Select each uncached pair using the MongoDB read membership and filter original events to this exact day. | cold_allocation_rules::cold_allocation_event
fn prepare_group_missing(
    prepared: &mut Prepared,
    budget: &mut OutputBudget,
    states: &[SandboxUsage],
    events: &BTreeMap<String, Vec<UsageEvent>>,
    slices: &[Range],
    cached: &BTreeSet<(u64, String)>,
) -> Result<bool> {
    for state in states {
        let events = events
            .get(state.sandbox_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        for slice in slices {
            if cached.contains(&(slice.from, state.sandbox_id.to_string())) {
                continue;
            }
            // Filtering must precede project: foreign-owner events outside this
            // day must not change its completeness. Crossing events stay in all
            // overlapping days, in the same full-width revision order.
            let selected: Vec<_> = events
                .iter()
                .filter(|event| cold_allocation_event(event.started_at, event.ended_at, *slice))
                .cloned()
                .collect();
            let projection = allocation::project(state, &selected, *slice);
            if !budget.admit(state, *slice, &projection)? {
                return Ok(false);
            }
            prepared
                .entry(slice.from)
                .or_default()
                .insert(state.sandbox_id.to_string(), projection);
        }
    }
    Ok(true)
}
