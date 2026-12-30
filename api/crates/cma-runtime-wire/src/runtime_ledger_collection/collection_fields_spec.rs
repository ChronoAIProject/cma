use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn collection_operation_rule(bytes: Seq<u8>) -> bool {
    crate::canonical_uuid::canonical_uuid_rule(bytes)
}

pub open spec fn collection_identifier_rule(text: Seq<char>) -> bool {
    crate::bounded_text::bounded_text_rule(text, 256, false)
}

pub open spec fn collection_cursor_rule(cursor: &Option<String>) -> bool {
    match cursor {
        None => true,
        Some(text) => crate::bounded_text::bounded_text_rule(text@, 4096, false),
    }
}
}
