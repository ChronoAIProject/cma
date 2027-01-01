verus! {

pub open spec fn claim_clock_rule(millis: i64, result: Result<u64>) -> bool {
    if millis < 0 {
        result == Err(MetricsError::Unavailable)
    } else {
        result matches Ok(seconds)
            && seconds as int * 1000 <= millis < (seconds as int + 1) * 1000
    }
}

pub open spec fn claim_generation_rule(generation: Option<i64>, result: Result<i64>) -> bool {
    &&& (result == Err(MetricsError::Unavailable))
        <==> !(generation matches Some(source) && source >= 1)
    &&& result matches Ok(accepted) ==> generation == Some(accepted) && accepted >= 1
    &&& result.is_ok() || result == Err(MetricsError::Unavailable)
}

pub open spec fn publication_count_rule(count: usize, result: Result<()>) -> bool {
    result == (if count <= 4 { Ok(()) } else { Err(MetricsError::Busy) })
}

pub open spec fn publication_bytes_rule(bytes: usize, result: Result<()>) -> bool {
    result == (if bytes <= 4_194_304 { Ok(()) } else { Err(MetricsError::Busy) })
}

pub open spec fn publication_fence_rule(matched: u64, result: Result<()>) -> bool {
    result == (if matched == 1 { Ok(()) } else { Err(MetricsError::Unavailable) })
}

pub open spec fn publication_delay_rule(pass_complete: bool, delay: i64) -> bool {
    &&& pass_complete ==> delay == 60_000
    &&& !pass_complete ==> delay == 1_000
}

pub open spec fn publication_commit_rule(outcome: PublicationCommit, result: Result<()>) -> bool {
    result == (if outcome is Committed { Ok(()) } else { Err(MetricsError::Unavailable) })
}

pub open spec fn publication_replace_rule(prior: Option<Result<bool>>, result: Result<bool>) -> bool {
    &&& prior.is_none() ==> result == Ok(true)
    &&& prior matches Some(decision) ==> result == decision
}

pub open spec fn publication_lease_filter_rule(
    lane: Lane,
    holder: &str,
    generation: i64,
    filter: PublicationLeaseFilter<'_>,
) -> bool {
    &&& crate::allocation_bucket_schema_plan::lane_key_rule(lane, filter.key)
    &&& filter.holder@ == holder@
    &&& filter.generation == generation
    &&& filter.comparison@ == "$gt"@
    &&& filter.lease_until@ == "$lease_until"@
    &&& filter.server_time@ == "$$NOW"@
}

pub open spec fn allocation_bucket_claim_rule(lane: Lane, claim: AllocationBucketClaim) -> bool {
    &&& crate::allocation_bucket_schema_plan::lane_key_rule(lane, claim.key)
    &&& claim.schema == 1
    &&& claim.lease_until@ == "$lease_until"@
    &&& claim.next_at@ == "$next_at"@
    &&& claim.conjunction@ == "$and"@
    &&& claim.comparison@ == "$lte"@
    &&& claim.server_time@ == "$$NOW"@
    &&& claim.generation_step == 1
    &&& claim.lease_ms == 60_000
}

pub open spec fn publication_add_bytes_rule(prior: usize, next: usize, bytes: usize) -> bool {
    bytes == prior as int + next as int
}

pub open spec fn allocation_bucket_erasure_rule(owner: &str, query: AllocationBucketErasure<'_>) -> bool {
    &&& query.owner@ == owner@
    &&& query.active_field@ == "active_subject_hash"@
    &&& query.status_field@ == "status"@
    &&& query.complete_status@ == "completed"@
    &&& query.array_type@ == "array"@
    &&& query.disjunction@ == "$or"@
    &&& query.exists_operator@ == "$exists"@ && query.exists
    &&& query.inequality_operator@ == "$ne"@
    &&& query.type_operator@ == "$type"@
}

pub open spec fn publication_owner_rule(deleting: bool, allowed: bool) -> bool {
    allowed <==> !deleting
}

}
