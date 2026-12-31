use cma_usage::{
    delivery_cursor, measured_delivery_fields, measured_delivery_key, measured_delivery_stream,
    measured_id_rule,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_delivery_cursor() {
    let initial = delivery_cursor("");
    assert(initial.is_none()); // checks delivery_cursor_rule as export_delivery_cursor with check_delivery_cursor in measured_delivery_keeps_typed_keys_and_identity
    let resumed = delivery_cursor("keep");
    assert(resumed matches Some(cursor) && cursor@ == "keep"@);
}

pub fn check_delivery_fields(stream: &str, source: &str)
    requires measured_id_rule(stream.spec_bytes(), true), measured_id_rule(source.spec_bytes(), true),
{
    let current = measured_delivery_fields(Some(1), stream, source);
    assert(current);
    let old = measured_delivery_fields(Some(0), stream, source);
    assert(!old); // checks measured_delivery_fields_rule as export_measured_delivery_fields with check_delivery_fields in measured_delivery_keeps_typed_keys_and_identity
    let malformed = measured_delivery_fields(Some(1), stream, "");
    assert(!malformed);
}

pub fn check_delivery_key() {
    proof {
        reveal_strlit("prefix/s"); reveal_strlit("prefix/"); reveal_strlit("s"); reveal_strlit("t");
        assert("prefix/s".spec_bytes() =~= "prefix/".spec_bytes() + "s".spec_bytes());
        assert("prefix/s".spec_bytes() != "prefix/".spec_bytes() + "t".spec_bytes());
    }
    let exact = measured_delivery_key("prefix/s", "prefix/", "s");
    assert(exact); // checks measured_delivery_key_rule as export_measured_delivery_key with check_delivery_key in measured_delivery_keeps_typed_keys_and_identity
    let changed = measured_delivery_key("prefix/s", "prefix/", "t");
    assert(!changed);
}

pub fn check_delivery_retained_id() {
    let exact = measured_delivery_stream("id", "id");
    assert(exact);
    proof { reveal_strlit("id"); reveal_strlit("other"); }
    let changed = measured_delivery_stream("id", "other");
    assert(!changed); // checks measured_delivery_stream_rule as export_measured_delivery_stream with check_delivery_retained_id in measured_delivery_keeps_typed_keys_and_identity
}

}
