use cma_usage::{delivery_cursor, measured_delivery_fields};
use vstd::prelude::*;

verus! {

fn check_delivery_cursor() {
    proof { reveal_strlit("measured-stream"); reveal_strlit(""); }
    let exact = delivery_cursor("measured-stream");
    assert(exact == Some("measured-stream")); // checks delivery_cursor_rule as export_delivery_cursor with check_delivery_cursor in measured_usage::measured_delivery_index_keeps_exact_stream_custody
    let first = delivery_cursor("");
    assert(first.is_none());
}

fn check_measured_delivery_fields(version: Option<i64>) {
    let valid = measured_delivery_fields(version, true, true);
    assert(valid <==> version == Some(1)); // checks measured_delivery_fields_rule as export_measured_delivery_fields with check_measured_delivery_fields in measured_usage::measured_delivery_index_keeps_exact_stream_custody
    let current = measured_delivery_fields(Some(1), true, true);
    let future = measured_delivery_fields(Some(2), true, true);
    let invalid_source = measured_delivery_fields(Some(1), true, false);
    assert(current && !future && !invalid_source);
}

}
