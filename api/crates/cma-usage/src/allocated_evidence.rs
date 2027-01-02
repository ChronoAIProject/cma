use crate::rules;
use crate::usage_amount::{Allocation, UsageError, UsageTotals};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FACTS: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MINUTE: u64 = 60;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct MinuteFact {
    pub part: u64,
    pub bucket_start: u64,
    pub started_at: u64,
    pub ended_at: u64,
    pub quantity: UsageTotals,
    pub retained_home_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Projection {
    pub facts: Vec<MinuteFact>,
    pub next_second: u64,
    pub complete: bool,
}

/// A cursor is either the source start, a minute boundary, or the source end.
/// Empty source transitions complete without manufacturing an interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_rule(start, stop, allocation, stored, cursor, result)))]
pub fn project_interval(
    start: u64,
    stop: u64,
    allocation: &Allocation,
    stored: &UsageTotals,
    cursor: u64,
) -> Result<Projection, UsageError> {
    if !rules::minute_cursor(start, stop, cursor) {
        return Err(UsageError::InvalidTime);
    }
    let whole = allocation.usage(stop - start)?;
    if stored.uptime_seconds != whole.uptime_seconds
        || stored.cpu_millis_seconds != whole.cpu_millis_seconds
        || stored.memory_mib_seconds != whole.memory_mib_seconds
        || stored.disk_gib_seconds != whole.disk_gib_seconds
        || (!allocation.running && (allocation.cpu_millis != 0 || allocation.memory_mib != 0))
    {
        return Err(UsageError::Conflict);
    }
    let mut next = cursor;
    let mut facts = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            cursor_valid(start, stop, cursor),
            start <= cursor <= next <= stop,
            facts.len() <= MAX_FACTS,
            page_prefix(start, stop, allocation, cursor, facts@, next),
            page_totals(allocation, (next as int) - cursor, sum(facts@)),
            source_valid(start, stop, allocation, stored),
        decreases stop - next
    ))]
    while next < stop && facts.len() < MAX_FACTS {
        let bucket = next / MINUTE * MINUTE;
        let end = (bucket + MINUTE).min(stop);
        let seconds = end - next;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn minute_arithmetic(start: u64, next: u64, bucket: u64, end: u64, stop: u64)
                requires
                    start <= next < stop,
                    bucket == next / 60 * 60,
                    end == if bucket as int + 60 <= stop { bucket as int + 60 } else { stop as int },
                ensures
                    bucket % 60 == 0,
                    bucket <= next < bucket as int + 60,
                    next < end <= stop,
                    end as int - next <= 60,
                    bucket / 60 >= start / 60,
            {
            }

            proof fn bounded_fact_quantity(a: &Allocation, seconds: u64)
                requires seconds <= 60
                ensures
                    a.cpu_millis as int * seconds <= u64::MAX,
                    a.memory_mib as int * seconds <= u64::MAX,
                    a.disk_gib as int * seconds <= u64::MAX,
            {
                assert(a.cpu_millis as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
                    requires seconds <= 60, 0 <= a.cpu_millis <= u32::MAX;
                assert(a.memory_mib as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
                    requires seconds <= 60, 0 <= a.memory_mib <= u32::MAX;
                assert(a.disk_gib as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
                    requires seconds <= 60, 0 <= a.disk_gib <= u32::MAX;
            }

            minute_arithmetic(start, next, bucket, end, stop);
            bounded_fact_quantity(allocation, seconds);
        }
        let fact = MinuteFact {
            part: bucket / MINUTE - start / MINUTE,
            bucket_start: bucket,
            started_at: next,
            ended_at: end,
            quantity: allocation.usage(seconds)?,
            retained_home_seconds: if allocation.disk_gib > 0 { seconds } else { 0 },
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn extend_page(start: u64, stop: u64, a: &Allocation, cursor: u64,
                facts: Seq<MinuteFact>, next: u64, f: MinuteFact)
                requires
                    page_prefix(start, stop, a, cursor, facts, next),
                    fact_boundaries(start, stop, f),
                    f.started_at == next,
                    page_totals(a, f.ended_at as int - next, fact_totals(f)),
                ensures page_prefix(start, stop, a, cursor, facts.push(f), f.ended_at),
            {
            }

            proof fn extend_totals(a: &Allocation, cursor: u64, facts: Seq<MinuteFact>, next: u64, f: MinuteFact)
                requires
                    page_totals(a, next as int - cursor, sum(facts)),
                    page_totals(a, f.ended_at as int - next, fact_totals(f)),
                ensures
                    page_totals(a, f.ended_at as int - cursor, sum(facts.push(f))),
            {
                let extended = facts.push(f);
                assert(extended.drop_last() =~= facts);
                reveal_with_fuel(sum, 2);
                vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.cpu_millis as int,
                    next as int - cursor, f.ended_at as int - next);
                vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.memory_mib as int,
                    next as int - cursor, f.ended_at as int - next);
                vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.disk_gib as int,
                    next as int - cursor, f.ended_at as int - next);
            }

            extend_page(start, stop, allocation, cursor, facts@, next, fact);
            extend_totals(allocation, cursor, facts@, next, fact);
        }
        facts.push(fact);
        next = end;
    }
    Ok(Projection {
        facts,
        next_second: next,
        complete: next == stop,
    })
}
