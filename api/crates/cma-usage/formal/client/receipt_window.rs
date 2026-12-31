use cma_usage::{window_decision, IndexedWindow, ReceiptPoint};
use vstd::prelude::*;

verus! {

pub fn check_window_boundary(sandbox: &String, owner: &String) {
    let window = IndexedWindow {
        schema: Some(2),
        revision: 1,
        sandbox,
        owner,
        start: 100,
        end: 200,
    };
    let inside = ReceiptPoint { schema: 2, sandbox: sandbox.as_str(), owner: owner.as_str(), at: 100 };
    let first = window_decision(&window, &inside, false);
    assert(first is Select); // checks window_decision_rule as receipt_window_decision with check_window_boundary in measured_receipt_discovery_checks_owner_and_window
    let repeated = window_decision(&window, &inside, true);
    assert(repeated is Corrupt);
    let outside = ReceiptPoint { at: 200, ..inside };
    let excluded = window_decision(&window, &outside, false);
    assert(excluded is Corrupt);
}

}
