use cma_usage::report_view_finish_rules::*;
use vstd::prelude::*;

verus! {

fn check_signed_count(count: u64) {
    let value = signed_count(count);
    assert(count <= i64::MAX ==> (value matches Some(x) && x as int == count as int)); // checks signed_count_rule as export_view_signed_count with check_signed_count in report_view_finish::keeps_retained_publication_authority
    assert(count > i64::MAX ==> value.is_none());
    let first = signed_count(0);
    let last = signed_count(i64::MAX as u64);
    assert(first == Some(0) && last == Some(i64::MAX));
    let refused = signed_count(u64::MAX);
    assert(refused.is_none());
}

fn check_view_finish_counts() {
    let exact = view_finish_counts(3, 3, 9, Some(3), Some(9));
    assert(exact); // checks view_finish_counts_rule as export_view_finish_counts with check_view_finish_counts in report_view_finish::keeps_retained_publication_authority
    let missing = view_finish_counts(3, 3, 9, None, Some(9));
    let charts = view_finish_counts(3, 3, 8, Some(3), Some(8));
    let rows = view_finish_counts(4, 3, 9, Some(3), Some(9));
    assert(!missing && !charts && !rows);
}

fn check_view_finish_lifetime() {
    let live = view_finish_lifetime(100, 100, 99);
    assert(live); // checks view_finish_lifetime_rule as export_view_finish_lifetime with check_view_finish_lifetime in report_view_finish::keeps_retained_publication_authority
    let expired = view_finish_lifetime(100, 100, 100);
    let moved = view_finish_lifetime(101, 100, 99);
    assert(!expired && !moved);
}

fn check_view_finish(key: &str, id: &str) {
    let ready = view_finish(key, 9, id, 5, 100, 200, true);
    assert(ready.publish_latest && ready.state@ == "view_ready"@ && ready.retire_after == 200); // checks view_finish_rule as export_view_finish with check_view_finish in report_view_finish::keeps_retained_publication_authority
    assert(ready.key@ == key@ && ready.report@ == id@ && ready.revision == 9 && ready.generation == 5);
    assert(ready.generated_at == 100 && ready.expiry == 200);
    let failed = view_finish(key, 9, id, 5, 100, 200, false);
    assert(!failed.publish_latest && failed.state@ == "view_failed"@ && failed.retire_after == 100);
}

fn check_view_finish_ack(count: u64) {
    let actual = view_finish_ack(count);
    assert(actual == (count == 1)); // checks view_finish_ack_rule as export_view_finish_ack with check_view_finish_ack in report_view_finish::keeps_retained_publication_authority
    let good = view_finish_ack(1);
    let absent = view_finish_ack(0);
    assert(good && !absent);
}

fn check_view_previous_retirement() {
    let grace = view_previous_retirement(100);
    assert(grace == Some(130)); // checks view_previous_retirement_rule as export_view_previous_retirement with check_view_previous_retirement in report_view_finish::keeps_retained_publication_authority
    let overflow = view_previous_retirement(u64::MAX);
    assert(overflow.is_none());
}
}
