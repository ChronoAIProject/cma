use cma_sandbox_domain::command_claim_request::check_command_claim;
use cma_sandbox_domain::command_ledger_error::CommandLedgerError;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_command_claim_bounds(holder: &str)
    requires
        holder@.len() == 1,
        holder@[0] == 'x',
        !holder@[0].is_whitespace(),
        encode_utf8(holder@).len() == 1,
{
    let accepted = check_command_claim(holder, Some(10), Some(70));
    let too_long = check_command_claim(holder, Some(10), Some(71));
    let reversed = check_command_claim(holder, Some(10), Some(9));
    let missing = check_command_claim(holder, None, Some(70));
    assert(accepted == Ok(()) && too_long == Err(CommandLedgerError::Invalid) && reversed == too_long && missing == too_long); // checks command_claim_request_result with command_claim_request_client::check_command_claim_bounds in command_claim_request_cases::a_command_claim_uses_exact_utc_seconds_and_holder_bytes
}

} // verus!
