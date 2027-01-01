verus! {

pub open spec fn allocation_read_admission_rule(
    path: AllocationReadPath, requested: usize, range: Range, admission: AllocationReadAdmission,
) -> bool {
    let elapsed = range.to as int - range.from as int;
    let allowed = match path {
        AllocationReadPath::Overlap | AllocationReadPath::SnapshotSlice =>
            requested <= 200 && elapsed <= 86_400,
        AllocationReadPath::RevisionSeek => requested <= 200 && 0 < elapsed <= 86_400,
        AllocationReadPath::ColdRange =>
            requested <= 8 && 0 < elapsed <= 2_592_000 && range.to <= i64::MAX as u64,
    };

    &&& ((admission is Busy) == !allowed)
    &&& ((admission is Empty) == (allowed && requested == 0))
    &&& ((admission is Read) == (allowed && requested > 0))
}

pub open spec fn allocation_revision_bounds_rule(
    after: u64, through: u64, bounds: Option<(i64, i64)>,
) -> bool {
    &&& (bounds.is_some() == (after < through <= i64::MAX as u64))
    &&& (bounds matches Some((start, end)) ==>
        start as int == after as int && end as int == through as int)
}

pub open spec fn allocation_signed_time_value(timestamp: u64) -> int {
    if timestamp <= i64::MAX as u64 {
        timestamp as int
    } else {
        timestamp as int - 18_446_744_073_709_551_616
    }
}

pub open spec fn allocation_signed_time_rule(timestamp: u64, signed: i64) -> bool {
    signed as int == allocation_signed_time_value(timestamp)
}

pub open spec fn allocation_revision_seek_rule(path: AllocationReadPath, server_order: bool) -> bool {
    server_order == (path is RevisionSeek)
}

pub open spec fn allocation_read_query_rule(
    path: AllocationReadPath, range: Range, query: &AllocationReadQuery,
) -> bool {
    &&& query.from as int == allocation_signed_time_value(range.from)
    &&& query.to as int == allocation_signed_time_value(range.to)
    &&& query.include_exact_start == !(path is Overlap)
    &&& query.revision_seek == (path is RevisionSeek)
}

pub open spec fn allocation_event_batch_limit_rule(
    count: usize, bytes: usize, incoming: usize, next: &AllocationEventBatchLimit,
) -> bool {
    let exact_count = count as int + 1;
    let exact_bytes = bytes as int + incoming as int;
    &&& next.count as int == if exact_count <= usize::MAX as int { exact_count } else { usize::MAX as int }
    &&& next.bytes as int == if exact_bytes <= usize::MAX as int { exact_bytes } else { usize::MAX as int }
    &&& next.admitted == (exact_count <= 100_000 && exact_bytes <= 67_108_864)
}

}
