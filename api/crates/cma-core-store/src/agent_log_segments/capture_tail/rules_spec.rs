verus! {

pub open spec fn capture_latest_anchor_rule(last: i64, active_start: i64, result: LatestAnchor) -> bool {
    match result {
        LatestAnchor::Active { position, first } =>
            first == active_start && position == last && first <= position,
        LatestAnchor::Sealed(position) => position == last && position < active_start,
    }
}

pub open spec fn capture_latest_identity_rule(
    agent: &str, stored: &str, expected: u64, sequence: u64, result: bool,
) -> bool {
    result <==> (agent@ == stored@ && sequence as int - expected as int == 0)
}

pub open spec fn capture_preview_count_rule(limit: usize, result: Option<usize>) -> bool {
    match result {
        Some(count) => count as int - limit as int == 1,
        None => limit == usize::MAX,
    }
}

pub open spec fn capture_latest_after_scan_rule<Row>(
    latest: Option<Row>, last: u64, result: LatestAfterScan<Row>,
) -> bool {
    match result {
        LatestAfterScan::Read => latest is None && last != 0,
        LatestAfterScan::Keep(row) => latest == row && (row is Some || last == 0),
    }
}

}
