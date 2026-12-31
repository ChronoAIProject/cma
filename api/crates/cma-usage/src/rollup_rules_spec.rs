verus! {

pub open spec fn rollup_source_rule(
    state: &SandboxUsage, requested: Range, day: u64, rollup: &RollupSource<'_>, result: bool,
) -> bool {
    let scope = (rollup.sandbox_id@, rollup.owner@) == (state.sandbox_id.0@, state.owner.0@);
    let compatible = rollup.version == 3 && rollup.continuity.is_some() && scope
        && rollup.interval == requested && day == rollup.day;
    let exact = state.revision == rollup.watermark
        && (rollup.tail == 0 || crate::sandbox_usage::current_allocation_rule(state, &state.allocation));
    let closed = state.revision > rollup.watermark && rollup.complete && rollup.tail == 0
        && (rollup.start_closed || requested.from <= state.created_at);
    result <==> compatible && (exact || closed)
}

pub open spec fn utc_rollup_day(timestamp: u64, day: u64) -> bool {
    day as int == timestamp as int / 86_400 * 86_400
}

pub open spec fn rollup_read_range_rule(count: usize, requested: Range, result: Result<u64>) -> bool {
    match result {
        Ok(day) => count <= 200 && requested.to as int - requested.from <= 86_400
            && utc_rollup_day(requested.from, day),
        Err(error) => error == MetricsError::Busy
            && (count > 200 || requested.to as int - requested.from > 86_400),
    }
}

pub open spec fn requested_rollup_slice_rule(
    slices: Seq<Range>, actual: Range, selected: Option<Range>,
) -> bool {
    let found = exists |index: int| 0 <= index < slices.len() && #[trigger] slices[index] == actual;
    selected == if found { Some(actual) } else { None }
}

pub open spec fn first_rollup_source_rule(
    states: Seq<SandboxUsage>, requested: Range, day: u64, rollup: &RollupSource<'_>,
    selected: Option<usize>,
) -> bool {
    match selected {
        Some(index) => index < states.len()
            && rollup_source_rule(&states[index as int], requested, day, rollup, true)
            && (0 < index ==> !rollup_source_rule(&states[0], requested, day, rollup, true))
            && (forall |prior: int| 0 <= prior < index
                ==> !#[trigger] rollup_source_rule(&states[prior], requested, day, rollup, true)),
        None => (
            (states.len() > 0 ==> !rollup_source_rule(&states[0], requested, day, rollup, true))
            && (forall |index: int| 0 <= index < states.len()
                ==> !#[trigger] rollup_source_rule(&states[index], requested, day, rollup, true))
        ),
    }
}

pub open spec fn rollup_evidence_field_rule(version: u32, field: Option<&str>) -> bool {
    match field {
        Some(field) => version == 3 && field@ == "revision_evidence"@,
        None => version != 3,
    }
}

pub open spec fn rollup_publication_rule(
    from: u64, observed: u64, revision: u64, plan: RollupPublication,
) -> bool {
    &&& utc_rollup_day(from, plan.day)
    &&& (plan.start_closed <==> from < observed)
    &&& (plan.expires.is_none() <==> plan.day as int + 2_678_400 > u64::MAX)
    &&& (plan.expires matches Some(expiration) ==> expiration as int == plan.day as int + 2_678_400)
    &&& plan.match_revision as int == if revision <= i64::MAX as u64 {
        revision as int
    } else {
        revision as int - 0x1_0000_0000_0000_0000int
    }
    &&& plan.legacy_versions@ == seq![1i32, 2i32]
}


pub open spec fn rollup_start_closed_rule(stored: Option<bool>, closed: bool) -> bool {
    closed <==> stored == Some(true)
}

}
