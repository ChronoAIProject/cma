use cma_core_store::sandbox_control_storage::records::rules::{control_index_agrees, IndexValue};
use vstd::prelude::*;

verus! {
    pub fn linked_control_indexes(actual: i64, intended: i64) {
        let projected =
            control_index_agrees("revision", IndexValue::Signed(actual), IndexValue::Signed(intended));
        let accepted = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-a"), IndexValue::Text("sandbox-a"));
        let foreign = control_index_agrees("sandbox_id", IndexValue::Text("sandbox-b"), IndexValue::Text("sandbox-a"));
        let wrong_width = control_index_agrees("revision", IndexValue::Unusable, IndexValue::Signed(1));
        let record = control_index_agrees("record", IndexValue::Unusable, IndexValue::Unusable);
        assert(projected == (actual == intended) && accepted && !foreign && !wrong_width && record); // checks control_index_agrees_rule with control_records_client::linked_control_indexes in control_records::control_indexes_keep_exact_identity_and_bson_types
    }
}
