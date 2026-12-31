verus! {

pub open spec fn legacy_log_source_rule(live: bool, captured: bool, needed: bool) -> bool {
    needed <==> live && !captured
}

pub open spec fn record_legacy_head_rule(
    agents: usize, cap: usize, rows: u64, head: u64, next: Option<u64>,
) -> bool {
    let sum = rows as int + head as int;
    &&& (next is None) <==> agents == cap
    &&& next matches Some(count) ==> count as int == if sum <= u64::MAX {
        sum
    } else {
        u64::MAX as int
    }
}

pub open spec fn legacy_log_probe_rule<T>(
    ids: &[T], expected_rows: u64, probe: Probe<T>,
) -> bool {
    &&& (probe is ExpectedRows) <==> expected_rows > 256
    &&& (probe is Empty) <==> expected_rows <= 256 && ids@.len() == 0
    &&& probe matches Probe::Read { ids: selected, limit, hint } ==> {
        &&& expected_rows <= 256
        &&& ids@.len() > 0
        &&& selected@ == ids@
        &&& limit == 257
        &&& hint@ == "agent_log_sequence"@
    }
}

pub open spec fn legacy_log_totals_rule(
    rows: Option<i64>, bytes: Option<i64>, verdict: Totals,
) -> bool {
    let valid = rows is Some && bytes is Some && rows.unwrap() > 0 && bytes.unwrap() > 0;
    if !valid {
        verdict is Invalid
    } else if rows.unwrap() > 256 {
        verdict is Rows
    } else if bytes.unwrap() > 4194304 {
        verdict is Bytes
    } else {
        verdict is Fits
    }
}

}
