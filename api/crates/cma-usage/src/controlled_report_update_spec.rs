verus! {

pub open spec fn controlled_report_update_rule(
    count: usize, key: &str, holder: &str, collection: &str,
    result: Result<[ControlledWrite<'_>; 2]>,
) -> bool {
    match result {
        Err(error) => count as nat > 200 && error is Busy,
        Ok(steps) => {
            &&& count as nat <= 200
            &&& steps@[0] matches ControlledWrite::Apply { collection: target }
                && target@ == collection@
            &&& steps@[1] matches ControlledWrite::Fence { key: slot, holder: worker }
                && slot@ == key@ && worker@ == holder@
        },
    }
}

pub open spec fn next_rollup_batch_rule(
    len: usize, before: usize, after: usize, result: Option<(usize, usize)>,
) -> bool {
    match result {
        None => before >= len && after == before,
        Some((start, end)) => {
            &&& start == before
            &&& after == end
            &&& start < end <= len
            &&& end as int <= start as int + 200
            &&& (end == len || end as int == start as int + 200)
        },
    }
}
}
