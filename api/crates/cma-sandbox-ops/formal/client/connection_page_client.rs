use cma_sandbox_ops::agent_worker::connection_page_rules::{
    connection_page_valid, connection_row_in_scope, ConnectionPageRow,
};
use cma_sandbox_ops::provenance_backfill_rules::provenance_prefix_at;
use vstd::prelude::*;

verus! {

pub fn check_connection_page_rule() {
    let rows = &[
        ConnectionPageRow { scoped: true, observed_sandbox: "one", routed_sandbox: "one" },
        ConnectionPageRow { scoped: true, observed_sandbox: "two", routed_sandbox: "two" },
    ];
    let mixed = &[
        ConnectionPageRow { scoped: true, observed_sandbox: "one", routed_sandbox: "one" },
        ConnectionPageRow { scoped: true, observed_sandbox: "two", routed_sandbox: "foreign" },
    ];
    let previous_key = [1u8];
    let following_key = [2u8];
    let first = previous_key.as_slice();
    let next = following_key.as_slice();
    let rows = rows.as_slice();
    let mixed = mixed.as_slice();
    assert(first@ == seq![1u8]);
    assert(next@ == seq![2u8]);
    assert(provenance_prefix_at(first@, next@, 0));
    assert forall|i: int| 0 <= i < rows@.len()
        implies #[trigger] connection_row_in_scope(&rows@[i]) by {
        if i != 0 {
            assert(i == 1);
        }
    }
    assert(!connection_row_in_scope(&mixed@[1]));
    let valid = connection_page_valid(rows, 2, 31, Some(first), Some((31, next)));
    let oversized = connection_page_valid(rows, 1, 31, Some(first), None);
    let foreign = connection_page_valid(mixed, 2, 31, Some(first), None);
    let displaced = connection_page_valid(rows, 2, 31, Some(first), Some((32, next)));
    let repeated = connection_page_valid(rows, 2, 31, Some(first), Some((31, first)));
    let regressed = connection_page_valid(rows, 2, 31, Some(next), Some((31, first)));
    let ghost exact = valid && !oversized && !foreign && !displaced && !repeated && !regressed;
    assert(exact); // checks connection_page_rule with check_connection_page_rule in retained_connection::connection_page_checks_every_row_and_the_strict_cursor
}

}
