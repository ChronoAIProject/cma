//! Decision rules for allocation bucket claims and transactional publication.
use crate::{
    allocation_bucket_schema_plan::Lane,
    sandbox_metrics::{MetricsError, Result},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_bucket_lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: i64 = 4;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_clock_rule(millis, result)))]
pub fn claim_clock(millis: i64) -> Result<u64> {
    if millis < 0 {
        return Err(MetricsError::Unavailable);
    }
    Ok((millis as u64) / 1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_generation_rule(generation, result)))]
pub fn claim_generation(generation: Option<i64>) -> Result<i64> {
    match generation {
        Some(value) if value >= 1 => Ok(value),
        _ => Err(MetricsError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_count_rule(count, result)))]
pub fn publication_count(count: usize) -> Result<()> {
    if count > PAGE_SIZE as usize {
        Err(MetricsError::Busy)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_bytes_rule(bytes, result)))]
pub fn publication_bytes(bytes: usize) -> Result<()> {
    if bytes > 4 * 1024 * 1024 {
        Err(MetricsError::Busy)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_fence_rule(matched, result)))]
pub fn publication_fence(matched: u64) -> Result<()> {
    if matched == 1 {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures publication_delay_rule(pass_complete, delay)))]
pub fn publication_delay(pass_complete: bool) -> i64 {
    if pass_complete {
        60_000
    } else {
        1_000
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationCommit {
    Committed,
    Retry,
    Unknown,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_commit_rule(outcome, result)))]
pub fn publication_commit_result(outcome: PublicationCommit) -> Result<()> {
    match outcome {
        PublicationCommit::Committed => Ok(()),
        PublicationCommit::Retry | PublicationCommit::Unknown | PublicationCommit::Failed => {
            Err(MetricsError::Unavailable)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_replace_rule(prior, result)))]
pub fn publication_replace(prior: Option<Result<bool>>) -> Result<bool> {
    match prior {
        Some(decision) => decision,
        None => Ok(true),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationLeaseFilter<'a> {
    pub key: &'static str,
    pub holder: &'a str,
    pub generation: i64,
    pub comparison: &'static str,
    pub lease_until: &'static str,
    pub server_time: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(filter =>
    ensures publication_lease_filter_rule(lane, holder, generation, filter)
))]
pub fn publication_lease_filter(
    lane: Lane,
    holder: &str,
    generation: i64,
) -> PublicationLeaseFilter<'_> {
    PublicationLeaseFilter {
        key: lane.key(),
        holder,
        generation,
        comparison: "$gt",
        lease_until: "$lease_until",
        server_time: "$$NOW",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationBucketClaim {
    pub key: &'static str,
    pub schema: i64,
    pub lease_until: &'static str,
    pub next_at: &'static str,
    pub conjunction: &'static str,
    pub comparison: &'static str,
    pub server_time: &'static str,
    pub generation_step: i64,
    pub lease_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures allocation_bucket_claim_rule(lane, claim)))]
pub fn allocation_bucket_claim(lane: Lane) -> AllocationBucketClaim {
    AllocationBucketClaim {
        key: lane.key(),
        schema: 1,
        lease_until: "$lease_until",
        next_at: "$next_at",
        conjunction: "$and",
        comparison: "$lte",
        server_time: "$$NOW",
        generation_step: 1,
        lease_ms: 60_000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bytes =>
    requires next <= usize::MAX - prior,
    ensures publication_add_bytes_rule(prior, next, bytes)
))]
pub fn publication_add_bytes(prior: usize, next: usize) -> usize {
    prior + next
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationBucketErasure<'a> {
    pub owner: &'a str,
    pub active_field: &'static str,
    pub status_field: &'static str,
    pub complete_status: &'static str,
    pub array_type: &'static str,
    pub disjunction: &'static str,
    pub exists_operator: &'static str,
    pub exists: bool,
    pub inequality_operator: &'static str,
    pub type_operator: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures allocation_bucket_erasure_rule(owner, query)))]
pub fn allocation_bucket_erasure(owner: &str) -> AllocationBucketErasure<'_> {
    AllocationBucketErasure {
        owner,
        active_field: "active_subject_hash",
        status_field: "status",
        complete_status: "completed",
        array_type: "array",
        disjunction: "$or",
        exists_operator: "$exists",
        exists: true,
        inequality_operator: "$ne",
        type_operator: "$type",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures publication_owner_rule(deleting, allowed)))]
pub fn publication_owner_allowed(deleting: bool) -> bool {
    !deleting
}
