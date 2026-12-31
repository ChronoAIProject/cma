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
}
