use cma_sandbox_ops::outbox_claim_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_outbox_page() {
    let known: [u16; 2] = [0, 1023];
    let unknown: [u16; 2] = [7, 1024];
    let none: [u16; 0] = [];
    let read = outbox_page(&known, 1024, 32);
    let outside = outbox_page(&unknown, 1024, 33);
    let large = outbox_page(&known, 1024, 33);
    let closed = outbox_page(&known, 1024, 0);
    let empty = outbox_page(&none, 1024, 8);
    proof { assert(unknown@[1] >= 1024); }
    assert(read is Read && outside is UnknownShard && large is TooLarge && closed is Empty && empty is Empty); // checks outbox_page_rule with outbox_claim_client::check_outbox_page in outbox_claim::a_page_asks_only_known_shards_and_a_bounded_number
}

pub fn check_claim_admitted() {
    let due = claim_admitted(10, 11, 10);
    let ended = claim_admitted(10, 10, 10);
    let early = claim_admitted(10, 11, 11);
    assert(due && !ended && !early); // checks claim_admitted_rule with outbox_claim_client::check_claim_admitted in outbox_claim::only_a_due_row_is_claimed_for_some_time
}

pub fn check_retry_due() {
    let later = retry_due(10, 11);
    let now = retry_due(10, 10);
    assert(later && !now); // checks retry_due_rule with outbox_claim_client::check_retry_due in outbox_claim::the_next_attempt_lies_ahead
}

}
