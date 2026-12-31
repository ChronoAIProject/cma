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

proof fn charge_rounding(scaled: int, width: int)
    requires 0 <= scaled <= 200 * width, width > 0,
    ensures ({
        let units = scaled / width + if scaled % width == 0 { 0int } else { 1int };
        0 <= units <= 200 && scaled <= units * width && (units - 1) * width < scaled
    }),
{
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(scaled, width);
    let whole = scaled / width;
    let rest = scaled % width;
    assert(0 <= rest < width);
    assert(scaled == whole * width + rest) by(nonlinear_arith)
        requires scaled == width * whole + rest,
    {}
    let units = whole + if rest == 0 { 0int } else { 1int };
    assert(0 <= units <= 200) by(nonlinear_arith)
        requires scaled == whole * width + rest, 0 <= scaled <= 200 * width,
            0 <= rest < width, width > 0, units == whole + if rest == 0 { 0int } else { 1int },
    {}
    assert(scaled <= units * width && (units - 1) * width < scaled) by(nonlinear_arith)
        requires scaled == whole * width + rest, 0 <= rest < width,
            units == whole + if rest == 0 { 0int } else { 1int },
    {}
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

pub proof fn total_transfer_charge(inputs: Seq<(Option<usize>, u32)>, max: usize)
    requires
        max > 0,
        forall|i: int| 0 <= i < inputs.len() ==> {
            let item = #[trigger] inputs[i];
            transfer_units_rule(item.0, max, item.1)
        },
    ensures
        buffered_bytes(inputs, max) * 200 <= charged_units(inputs) * max,
        charged_units(inputs) <= 400 ==> buffered_bytes(inputs, max) <= 2 * max,
    decreases inputs.len(),
{
    if inputs.len() != 0 {
        let prefix = inputs.drop_last();
        assert forall|i: int| 0 <= i < prefix.len() implies {
            let item = #[trigger] prefix[i];
            transfer_units_rule(item.0, max, item.1)
        } by {
            assert(prefix[i] == inputs[i]);
        }
        total_transfer_charge(prefix, max);
        let bytes_before = buffered_bytes(prefix, max);
        let charge_before = charged_units(prefix);
        let next = inputs[inputs.len() - 1];
        let bytes_next = clamped_bytes(next.0, max);
        let charge_next = next.1 as int;
        assert(inputs.last() == next);
        assert(transfer_units_rule(next.0, max, next.1));
        assert((bytes_before + bytes_next) * 200 <= (charge_before + charge_next) * max)
            by(nonlinear_arith)
            requires bytes_before * 200 <= charge_before * max,
                bytes_next * 200 <= charge_next * max,
        {}
    }
    let bytes = buffered_bytes(inputs, max);
    let units = charged_units(inputs);
    assert(units <= 400 ==> bytes <= 2 * max) by(nonlinear_arith)
        requires bytes * 200 <= units * max, max > 0,
    {}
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
