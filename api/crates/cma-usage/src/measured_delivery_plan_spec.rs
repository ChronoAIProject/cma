use crate::measured_record_rules::measured_id_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn delivery_cursor_rule(after: &str, result: Option<&str>) -> bool {
    &&& (result.is_none() <==> after.spec_bytes().len() == 0)
    &&& (result matches Some(cursor) ==> cursor == after)
}

pub open spec fn measured_delivery_fields_rule(
    version: Option<i64>, stream: &str, source: &str, accepted: bool,
) -> bool {
    accepted <==> version == Some(1)
        && measured_id_rule(stream.spec_bytes(), true)
        && measured_id_rule(source.spec_bytes(), true)
}

pub open spec fn measured_delivery_key_rule(stored: &str, prefix: &str, stream: &str, accepted: bool) -> bool {
    accepted <==> stored.spec_bytes() == prefix.spec_bytes() + stream.spec_bytes()
}

pub open spec fn measured_delivery_stream_rule(expected: &str, retained: &str, accepted: bool) -> bool {
    accepted <==> retained@ == expected@
}

}
