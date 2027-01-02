use cma::store::outbox_debts::settlement::owner_gate::settlement_is_closed;
use vstd::prelude::*;

verus! {
fn each_retained_debt_kind_blocks_settlement() {
    let missing = settlement_is_closed(false, true);
    let unresolved = settlement_is_closed(true, false);
    let both = settlement_is_closed(false, false);
    let clear = settlement_is_closed(true, true);
    assert(!missing && !unresolved && !both && clear); // checks outbox_owner_settlement_rule with each_retained_debt_kind_blocks_settlement in store::outbox_debts::settlement::owner_gate_tests::missing_and_unresolved_debts_each_hold
}
}
