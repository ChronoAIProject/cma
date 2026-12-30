use cma_usage::{report_finish_counts, report_finish_lifetime, report_finish_plan};
use vstd::prelude::*;

verus! {

fn check_report_finish_counts() {
    let exact = report_finish_counts(2, 2, 6, Some(2), Some(6));
    assert(exact); // checks report_finish_counts_rule as export_report_finish_counts with check_report_finish_counts in report_finish::report_finish_preserves_exact_terminal_writes
    let short = report_finish_counts(2, 2, 5, Some(2), Some(5));
    let missing = report_finish_counts(2, 2, 6, None, Some(6));
    assert(!short && !missing);
}

fn check_report_finish_lifetime() {
    let alive = report_finish_lifetime(120, 120, 119);
    assert(alive); // checks report_finish_lifetime_rule as export_report_finish_lifetime with check_report_finish_lifetime in report_finish::report_finish_preserves_exact_terminal_writes
    let expired = report_finish_lifetime(120, 120, 120);
    let different = report_finish_lifetime(121, 120, 119);
    assert(!expired && !different);
}

fn check_report_finish_plan() {
    let retained = report_finish_plan(Some((120, 60)), true);
    assert(retained.publish_pointer); // checks report_finish_plan_rule as export_report_finish_plan with check_report_finish_plan in report_finish::report_finish_preserves_exact_terminal_writes
    assert(retained.state@ == "view_ready"@ && retained.retired_at == Some(120) && retained.complete);
    let failed = report_finish_plan(Some((120, 60)), false);
    assert(!failed.publish_pointer && failed.state@ == "view_failed"@ && failed.retired_at == Some(60) && !failed.complete);
    let ordinary = report_finish_plan(None, true);
    assert(!ordinary.publish_pointer && ordinary.state@ == "ready"@ && ordinary.retired_at.is_none() && ordinary.complete);
}

}
