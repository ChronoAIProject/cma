use cma_core_store::sandbox_storage::records::rules::signed_field;
use vstd::prelude::*;

verus! {
    pub fn linked_signed_field(observed: Option<i64>, expected: i64) {
        let checked = signed_field(observed, expected);
        let exact = signed_field(Some(13), 13);
        let different = signed_field(Some(14), 13);
        let missing = signed_field(None, 13);
        assert(checked == (observed == Some(expected)) && exact && !different && !missing); // checks sandbox_signed_field_rule with records_client::linked_signed_field in sandbox_record_fields::retained_fields_require_the_original_type_and_value
    }
}
