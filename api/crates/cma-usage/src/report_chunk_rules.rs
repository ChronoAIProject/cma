#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_chunk_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_chunk_add_rule(accumulated, document_bytes, result)
))]
pub fn report_chunk_add(accumulated: i64, document_bytes: i64) -> Option<i64> {
    accumulated.checked_add(document_bytes)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChunkChildren {
    Rows,
    Charts,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportChunkPlan {
    pub remaining_bytes: i64,
    pub bytes: i64,
    pub rows: i64,
    pub charts: i64,
    pub children: [Option<ChunkChildren>; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_chunk_plan_rule(bytes, cap, rows, charts, result)
))]
pub fn report_chunk_plan(
    bytes: i64,
    cap: i64,
    rows: usize,
    charts: usize,
) -> Option<ReportChunkPlan> {
    if bytes < 0 || bytes > cap {
        return None;
    }
    Some(ReportChunkPlan {
        remaining_bytes: cap - bytes,
        bytes,
        rows: rows as i64,
        charts: charts as i64,
        children: [
            if rows == 0 {
                None
            } else {
                Some(ChunkChildren::Rows)
            },
            if charts == 0 {
                None
            } else {
                Some(ChunkChildren::Charts)
            },
        ],
    })
}
