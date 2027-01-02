use cma_api_rest::access_receipt::*;
use vstd::prelude::*;

verus! {

pub fn check_access_reply() {
    let confirmed = access_reply(true);
    let absent = access_reply(false);
    assert(confirmed is NoContent);
    assert(absent is SessionRequired); // checks access_reply_rule with access_receipt_client::check_access_reply in only_a_reconciled_request_can_confirm_access
}

}
