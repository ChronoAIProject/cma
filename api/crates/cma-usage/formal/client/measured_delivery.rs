use cma_usage::{
    delivery_cursor, measured_delivery_fields, measured_delivery_key, measured_delivery_stream,
    measured_id_rule,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_delivery_cursor(empty: &str, keep: &str)
    requires empty.spec_bytes() == seq![], keep.spec_bytes() == seq![b'k', b'e', b'e', b'p'],
{
    let initial = delivery_cursor(empty);
    assert(initial.is_none()); // checks delivery_cursor_rule as export_delivery_cursor with measured_delivery::check_delivery_cursor in measured_delivery_keeps_typed_keys_and_identity
    let resumed = delivery_cursor(keep);
    assert(resumed matches Some(cursor) && cursor == keep);
}

pub fn check_delivery_fields(stream: &str, source: &str, empty: &str)
    requires
        measured_id_rule(stream.spec_bytes(), true), measured_id_rule(source.spec_bytes(), true),
        empty.spec_bytes() == seq![],
{
    let current = measured_delivery_fields(Some(1), stream, source);
    assert(current);
    let old = measured_delivery_fields(Some(0), stream, source);
    assert(!old); // checks measured_delivery_fields_rule as export_measured_delivery_fields with measured_delivery::check_delivery_fields in measured_delivery_keeps_typed_keys_and_identity
    let malformed = measured_delivery_fields(Some(1), stream, empty);
    assert(!malformed);
}

pub fn check_delivery_key(stored: &str, prefix: &str, stream: &str, wrong: &str)
    requires
        stored.spec_bytes() == prefix.spec_bytes() + stream.spec_bytes(),
        stored.spec_bytes() != prefix.spec_bytes() + wrong.spec_bytes(),
{
    let exact = measured_delivery_key(stored, prefix, stream);
    assert(exact); // checks measured_delivery_key_rule as export_measured_delivery_key with measured_delivery::check_delivery_key in measured_delivery_keeps_typed_keys_and_identity
    let changed = measured_delivery_key(stored, prefix, wrong);
    assert(!changed);
}

pub fn check_delivery_retained_id() {
    let exact = measured_delivery_stream("id", "id");
    assert(exact);
    proof { reveal_strlit("id"); reveal_strlit("other"); }
    let changed = measured_delivery_stream("id", "other");
    assert(!changed); // checks measured_delivery_stream_rule as export_measured_delivery_stream with measured_delivery::check_delivery_retained_id in measured_delivery_keeps_typed_keys_and_identity
}

}
