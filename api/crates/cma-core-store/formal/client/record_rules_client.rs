use cma_core_store::sandbox_storage::record_rules::{
    stored_field, stored_number_matches, stored_text_matches, topology_prefix, StoredField,
};
use vstd::prelude::*;

verus! {
    pub fn a_missing_text_never_matches() {
        proof {
            reveal_strlit("a1");
            reveal_strlit("a2");
            assert("a1"@[1] != "a2"@[1]);
        }
        let same = stored_text_matches(Some("a1"), "a1");
        let other = stored_text_matches(Some("a2"), "a1");
        let missing = stored_text_matches(None, "a1");
        assert(same && !other && !missing); // checks stored_text_rule with record_rules_client::a_missing_text_never_matches in sandbox_records::only_an_equal_field_of_its_type_matches
    }

    pub fn a_missing_number_never_matches(stored: i64, expected: i64) {
        let any = stored_number_matches(Some(stored), expected);
        let missing = stored_number_matches(None, expected);
        assert(any == (stored == expected) && !missing); // checks stored_number_rule with record_rules_client::a_missing_number_never_matches in sandbox_records::only_an_equal_field_of_its_type_matches
    }

    pub fn an_absent_value_is_an_explicit_null(value: u64) {
        let present = stored_field(Some(value));
        let absent = stored_field(None::<u64>);
        assert(present == StoredField::Value(value) && absent is Null); // checks stored_field_rule with record_rules_client::an_absent_value_is_an_explicit_null in sandbox_records::an_absent_text_is_an_explicit_null
    }

    pub fn a_refusal_keeps_its_own_text() {
        proof {
            reveal_strlit("");
            reveal_strlit("inspect Mongo transaction topology: ");
        }
        let refused = topology_prefix(true);
        let failed = topology_prefix(false);
        assert(refused@.len() == 0 && failed@ == "inspect Mongo transaction topology: "@); // checks topology_prefix_rule with record_rules_client::a_refusal_keeps_its_own_text in sandbox_records::an_unasked_server_is_described
    }
}
