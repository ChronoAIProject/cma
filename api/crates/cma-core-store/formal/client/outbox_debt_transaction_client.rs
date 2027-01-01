use cma_core_store::outbox_debt_transaction::rules::*;
use cma_types::OutboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_first_activation_rule(now_ms: i64) {
    let pending = first_activation(OutboxStatus::Pending, now_ms);
    let guard = first_activation(OutboxStatus::GuardPending, now_ms);
    let settled = first_activation(OutboxStatus::Settled, now_ms);
    let dead = first_activation(OutboxStatus::DeadLetter, now_ms);
    assert(pending == Some(now_ms) && guard is None && settled is None && dead is None); // checks first_activation_rule with outbox_debt_transaction_client::check_first_activation_rule in outbox_debt_transaction::a_new_debt_row_records_activation_only_when_pending
}

}
