use cma_operation_runner::fenced_timeout::revive_home_requests::*;
use vstd::prelude::*;

verus! {

fn accept_home(values: (u8, u8)) -> (result: Result<(), u8>)
    ensures result == if values == (20, 30) { Ok(()) } else { Err(41) },
{
    if values.0 == 20 && values.1 == 30 { Ok(()) } else { Err(41) }
}

fn render_request(binding: u8) -> (result: Result<u8, u8>)
    ensures result == if binding == 10 { Ok(50) } else { Err(42) },
{
    if binding == 10 { Ok(50) } else { Err(42) }
}

fn advance_request(input: (u8, u64)) -> (output: (u8, u8))
    ensures output == (input.0, if input.1 == 9 { 60 } else { 61 }),
{
    (input.0, if input.1 == 9 { 60 } else { 61 })
}

pub fn home_and_original_request_qualify_in_order() {
    proof {
        assert(accept_home.ensures(((21u8, 30u8),), Err(41u8)));
        assert(accept_home.ensures(((20u8, 30u8),), Ok(())));
        assert(one_revive_answer(accept_home, (21u8, 30u8)));
        assert(one_revive_answer(accept_home, (20u8, 30u8)));
        assert(render_request.ensures((99u8,), Err(42u8)));
        assert(render_request.ensures((10u8,), Ok(50u8)));
        assert(one_revive_answer(render_request, 99u8));
        assert(one_revive_answer(render_request, 10u8));
        assert(advance_request.ensures(((50u8, 9u64),), (50u8, 60u8)));
        assert(one_revive_answer(advance_request, (50u8, 9u64)));
    }

    let source_error = prepare_revive_home_requests(
        Err(40u8), 9, accept_home, render_request, advance_request,
    );
    let home_error = prepare_revive_home_requests(
        Ok((99u8, 21u8, 30u8)), 9, accept_home, render_request, advance_request,
    );
    let render_error = prepare_revive_home_requests(
        Ok((99u8, 20u8, 30u8)), 9, accept_home, render_request, advance_request,
    );
    let accepted = prepare_revive_home_requests(
        Ok((10u8, 20u8, 30u8)), 9, accept_home, render_request, advance_request,
    );
    assert(source_error == Err(40u8) && home_error == Err(41u8) && render_error == Err(42u8) && (accepted matches Ok(plan) && plan.binding == 10 && plan.home == 20 && plan.previous == 50 && plan.successor == 60)); // checks prepare_revive_home_requests_rule with revive_home_client::home_and_original_request_qualify_in_order in fenced_timeout::revive_home_requests::home_and_original_request_qualify_in_order
}

pub proof fn only_one_answer_for_the_reached_request<Input, Output, F: FnOnce(Input) -> Output>(
    call: F,
    input: Input,
    left: Output,
    right: Output,
)
    requires one_revive_answer(call, input),
        call.ensures((input,), left), call.ensures((input,), right),
    ensures left == right,
{
}

}
