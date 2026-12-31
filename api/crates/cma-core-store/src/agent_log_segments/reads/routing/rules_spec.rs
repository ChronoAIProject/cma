verus! {

pub open spec fn segment_page_side_rule(
    after: i64, end: i64, next: i64, active_start: i64, result: PageSide,
) -> bool {
    match result {
        PageSide::Sealed(position) => position == next && next <= end && next < active_start,
        PageSide::Active => (active_start <= next <= end) || (end < next && after == end),
        PageSide::Complete => end < next && after != end,
    }
}

pub open spec fn segment_sealed_scan_end_rule(end: i64, sealed_through: i64, result: i64) -> bool {
    result <= end && result <= sealed_through && (result == end || result == sealed_through)
}

pub open spec fn segment_active_scan_rule<Proof>(
    next: i64, end: i64, active_start: i64, last: i64, count: i64, proof: Option<Proof>,
    result: ActiveScan<Proof>,
) -> bool {
    match result {
        ActiveScan::Skip => proof is Some && count <= 0,
        ActiveScan::Witness { position, proof_start, proof: selected } =>
            proof == Some(selected) && count > 0 && end < next
                && position == last && proof_start == active_start,
        ActiveScan::ProvedPage { start, end: stop, proof_start, proof: selected } =>
            proof == Some(selected) && count > 0 && next <= end
                && start == next && stop == end && proof_start == active_start,
        ActiveScan::Full { start, end: stop } =>
            proof is None && count != 0 && start == active_start && stop == last,
        ActiveScan::Empty => proof is None && count == 0,
    }
}

pub open spec fn segment_active_byte_count_rule(observed: i64, stored: i64, result: bool) -> bool {
    result <==> observed as int - stored as int == 0
}

}
