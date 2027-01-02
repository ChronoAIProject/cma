verus! {

pub open spec fn bucket_direct_read_rule(
    requested: Range,
    retained: Range,
    has_continuity: bool,
    direct: bool,
) -> bool {
    direct <==> retained == requested && has_continuity
}

pub open spec fn bucket_read_admission_rule(enabled: bool, result: Result<()>) -> bool {
    result == (if enabled { Ok(()) } else { Err(MetricsError::ViewDisabled) })
}

pub open spec fn bucket_cold_read_rule(cached: usize, required: bool) -> bool {
    required <==> cached == 0
}

pub open spec fn bucket_followup_read_rule(pending: usize, required: bool) -> bool {
    required <==> pending > 0
}

pub open spec fn bucket_read_slice_rule(from: u64, through: u64, slice: (u64, Range)) -> bool {
    let day = slice.0 as int;
    let range = slice.1;
    &&& day % 86_400 == 0
    &&& day <= from < day + 86_400
    &&& range.from == from
    &&& range.to == if through <= day + 86_400 { through as int } else { day + 86_400 }
}

pub open spec fn bucket_delta_request_rule(
    sandbox_id: &str,
    current: u64,
    retained: Option<u64>,
    request: Option<AllocationDelta<'_>>,
) -> bool {
    &&& request.is_some() == retained.is_some()
    &&& request matches Some(delta) ==> delta.sandbox_id@ == sandbox_id@
        && Some(delta.after_revision) == retained && delta.through_revision == current
}

pub open spec fn bucket_projection_source_rule(
    source: Result<bool>,
    requested: Range,
    retained: Range,
    continuity: bool,
    result: Result<BucketProjectionSource>,
) -> bool {
    let direct = requested == retained && continuity;
    &&& result.is_ok() == source.is_ok()
    &&& source matches Err(error) ==> result == Err(error)
    &&& (result == Ok(BucketProjectionSource::Seek)) <==> source == Ok(false)
    &&& (result == Ok(BucketProjectionSource::Direct)) <==> source == Ok(true) && direct
    &&& (result == Ok(BucketProjectionSource::Boundary)) <==> source == Ok(true) && !direct
}

}
