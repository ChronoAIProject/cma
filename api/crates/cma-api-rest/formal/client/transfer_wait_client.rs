use cma_api_rest::transfer_charge::*;
use vstd::prelude::*;

verus! {

pub fn check_transfer_attempt(units: u32, immediate: Result<u16,u8>) {
    let plan = transfer_attempt(units, immediate);
    assert(immediate is Err ==> plan == TransferAttempt::Queue(units)); // checks transfer_attempt_rule with transfer_wait_client::check_transfer_attempt in transfer_wait_preserves_immediate_and_queued_custody
    let held = transfer_attempt(71, Ok::<u16,u8>(19));
    let queued = transfer_attempt(71, Err::<u16,u8>(20));
    assert(held == TransferAttempt::Immediate(19) && queued == TransferAttempt::Queue(71));
}

pub fn check_transfer_waiter(observed: Result<u16,u8>) {
    let result = transfer_waiter(observed);
    assert(result.is_some() == (observed is Ok)); // checks transfer_waiter_rule with transfer_wait_client::check_transfer_waiter in transfer_wait_preserves_immediate_and_queued_custody
    let held = transfer_waiter(Ok::<u16,u8>(9));
    let refused = transfer_waiter(Err::<u16,u8>(9));
    assert(held == Some(9) && refused.is_none());
}

pub fn check_transfer_wait_result(observed: Result<Result<u16,u8>,u32>) {
    let result = transfer_wait_result(observed);
    assert(result.is_some() <==> observed is Ok && observed->Ok_0 is Ok); // checks transfer_wait_result_rule with transfer_wait_client::check_transfer_wait_result in transfer_wait_preserves_immediate_and_queued_custody
    let held = transfer_wait_result(Ok::<_,u32>(Ok::<u16,u8>(17)));
    let expired = transfer_wait_result(Err::<Result<u16,u8>,u32>(18));
    assert(held == Some(17) && expired.is_none());
}

pub fn check_transfer_operation() {
    let units = transfer_operation_units();
    assert(units == 25); // checks transfer_operation_rule with transfer_wait_client::check_transfer_operation in transfer_wait_preserves_immediate_and_queued_custody
    assert(units as int * 16 == 400);
}

}
