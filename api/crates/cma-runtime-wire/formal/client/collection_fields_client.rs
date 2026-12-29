use cma_runtime_wire::runtime_ledger_collection::collection_field_proofs::{
    cursor_valid, identifier as collection_identifier, valid_operation,
};

verus! {
spec fn refused_collection_text(text: Seq<char>, limit: nat) -> bool {
    let len = encode_utf8(text).len();
    len == 0 || len > limit || exists |index: int| 0 <= index < text.len() && {
        let code = (#[trigger] text[index]) as u32;
        code <= 31 || 127 <= code <= 159
    }
}

pub fn check_collection_operation(value: &str) {
    let valid = valid_operation(value);
    assert(valid == expected_uuid(value.spec_bytes())); // checks collection_operation_rule with check_collection_operation in ledger_hex::ledger_collection_operation_requires_canonical_nonzero_uuid
}

pub fn check_collection_identifier(value: &str) {
    let valid = collection_identifier(value);
    assert(!valid == refused_collection_text(value@, 256)); // checks collection_identifier_rule with check_collection_identifier in ledger_hex::ledger_collection_group_identifiers_keep_wire_grammar
}

pub fn check_collection_cursor(cursor: &Option<String>) {
    let valid = cursor_valid(cursor);
    let ghost refused = cursor is Some && refused_collection_text(cursor->Some_0@, 4096);
    assert(!valid == refused); // checks collection_cursor_rule with check_collection_cursor in ledger_hex::ledger_collection_cursor_keeps_optional_4096_byte_envelope
}
}
