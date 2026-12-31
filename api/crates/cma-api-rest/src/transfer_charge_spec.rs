verus! {

pub open spec fn clamped_bytes(size: Option<usize>, max: usize) -> int {
    if size.is_some() && size.unwrap() <= max {
        size.unwrap() as int
    } else {
        max as int
    }
}

pub open spec fn transfer_units_rule(size: Option<usize>, max: usize, units: u32) -> bool {
    let charge = units as int;
    let bytes = clamped_bytes(size, max);
    &&& 4 <= charge <= 200
    &&& bytes * 200 <= charge * max
    &&& (charge > 4 ==> (charge - 1) * max < bytes * 200)
}

pub open spec fn buffered_bytes(inputs: Seq<(Option<usize>, u32)>, max: usize) -> int
    decreases inputs.len(),
{
    if inputs.len() == 0 {
        0
    } else {
        buffered_bytes(inputs.drop_last(), max) + clamped_bytes(inputs.last().0, max)
    }
}

pub open spec fn charged_units(inputs: Seq<(Option<usize>, u32)>) -> int
    decreases inputs.len(),
{
    if inputs.len() == 0 {
        0
    } else {
        charged_units(inputs.drop_last()) + inputs.last().1
    }
}

pub open spec fn transfer_attempt_rule<P,E>(units: u32, immediate: Result<P,E>, result: TransferAttempt<P>) -> bool {
    &&& (immediate is Ok ==> result == TransferAttempt::Immediate(immediate->Ok_0))
    &&& (immediate is Err ==> result == TransferAttempt::Queue(units))
}

pub open spec fn transfer_waiter_rule<W,E>(observed: Result<W,E>, result: Option<W>) -> bool {
    &&& (result.is_some() <==> observed is Ok)
    &&& (result.is_some() ==> result.unwrap() == observed->Ok_0)
}

pub open spec fn transfer_wait_result_rule<P,E,D>(observed: Result<Result<P,E>,D>, result: Option<P>) -> bool {
    &&& (result.is_some() <==> observed is Ok && observed->Ok_0 is Ok)
    &&& (result.is_some() ==> result.unwrap() == (observed->Ok_0)->Ok_0)
}

pub open spec fn transfer_operation_rule(result: u32) -> bool {
    result == 25
}

}
