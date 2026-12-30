verus! {

pub open spec fn report_chunk_add_rule(accumulated: i64, document_bytes: i64, result: Option<i64>) -> bool {
    let exact = accumulated as int + document_bytes as int;
    match result {
        None => exact < i64::MIN || exact > i64::MAX,
        Some(bytes) => bytes as int == exact,
    }
}

pub open spec fn report_chunk_plan_rule(bytes: i64, cap: i64, rows: usize, charts: usize, result: Option<ReportChunkPlan>) -> bool {
    match result {
        None => bytes < 0 || bytes > cap,
        Some(plan) => {
            &&& 0 <= bytes <= cap
            &&& plan.bytes == bytes
            &&& plan.remaining_bytes as int + bytes as int == cap
            &&& plan.rows == rows as i64
            &&& plan.charts == charts as i64
            &&& (plan.children@[0] == Some(ChunkChildren::Rows) <==> rows != 0)
            &&& (plan.children@[0].is_none() <==> rows == 0)
            &&& (plan.children@[1] == Some(ChunkChildren::Charts) <==> charts != 0)
            &&& (plan.children@[1].is_none() <==> charts == 0)
        },
    }
}

}
