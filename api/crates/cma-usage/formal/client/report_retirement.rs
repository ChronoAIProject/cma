use cma_usage::{report_retired_state, report_retirement_fenced, report_sweep_batch, report_sweep_order, report_sweep_receipt, ChildFamily};
use vstd::prelude::*;

verus! {

fn check_report_retired_state() {
    let view = report_retired_state(true);
    assert(view@ == "view_retired"@); // checks report_retired_state_rule as export_report_retired_state with check_report_retired_state in report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    let ordinary = report_retired_state(false);
    assert(ordinary@ == "retired"@);
}

fn check_report_sweep_order() {
    let projected = report_sweep_order(true);
    assert(projected@[0] == Some(ChildFamily::Rows)); // checks report_sweep_order_rule as export_report_sweep_order with check_report_sweep_order in report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    assert(projected@[1] == Some(ChildFamily::Charts) && projected@[2] == Some(ChildFamily::Derived)
        && projected@[3] == Some(ChildFamily::Contributors));
    let ordinary = report_sweep_order(false);
    assert(ordinary@[2].is_none() && ordinary@[3].is_none());
}

fn check_report_sweep_batch() {
    let partial = report_sweep_batch(65, 64);
    assert(partial.remaining == 0); // checks report_sweep_batch_rule as export_report_sweep_batch with check_report_sweep_batch in report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    assert(partial.count == 64 && !partial.exhausted);
    let exact = report_sweep_batch(64, 64);
    let empty = report_sweep_batch(0, 64);
    assert(exact.count == 64 && exact.exhausted);
    assert(empty.count == 0 && empty.exhausted && empty.remaining == 64);
}

fn check_report_sweep_receipt() {
    let exact = report_sweep_receipt(false, false, Some(64), 64);
    assert(exact); // checks report_sweep_receipt_rule as export_report_sweep_receipt with check_report_sweep_receipt in report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    let short = report_sweep_receipt(false, false, Some(63), 64);
    let issue = report_sweep_receipt(false, true, Some(64), 64);
    assert(!short && !issue);
}

fn check_report_retirement_fenced() {
    let exact = report_retirement_fenced(1);
    assert(exact); // checks report_retirement_fenced_rule as export_report_retirement_fenced with check_report_retirement_fenced in report_retirement::retirement_keeps_exact_parent_and_delete_receipt
    let none = report_retirement_fenced(0);
    let extra = report_retirement_fenced(2);
    assert(!none && !extra);
}

}
