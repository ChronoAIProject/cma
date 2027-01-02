use cma_usage as usage;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_measured_page(
    prefix: &str, cursor: &str, foreign: &str, non_ascii: &str,
)
    requires
        prefix.spec_bytes() == seq![b's', b'/'],
        cursor.spec_bytes() == seq![b's', b'/', b'1'],
        foreign.spec_bytes() == seq![b't', b'/', b'1'],
        non_ascii.spec_bytes() == seq![195u8, 169u8, b'/'],
{
    let start = usage::measured_page_start(prefix, None);
    assert(start matches Some(usage::MeasuredPageStart::Prefix));
    let continuation = usage::measured_page_start(prefix, Some(cursor));
    assert(continuation matches Some(usage::MeasuredPageStart::After(actual)) && actual@ == cursor@); // checks measured_page_rule as export_measured_page with check_measured_page in store::measured_export_keys::tests::measured_inventory_bounds_use_typed_bson_ids
    let refused = usage::measured_page_start(prefix, Some(foreign));
    let non_ascii = usage::measured_page_start(non_ascii, None);
    assert(refused.is_none() && non_ascii.is_none());
}

pub fn check_measured_key_shape() {
    let sole_field = usage::measured_key_shape(1);
    assert(sole_field); // checks measured_key_shape_rule as export_measured_key_shape with check_measured_key_shape in store::measured_export_keys::tests::measured_inventory_bounds_use_typed_bson_ids
    let empty = usage::measured_key_shape(0);
    let extra = usage::measured_key_shape(2);
    assert(!empty && !extra);
}

}
