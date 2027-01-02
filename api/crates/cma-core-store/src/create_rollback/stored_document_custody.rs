//! Qualify a read-back BSON document against its original expected document.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_document_custody_spec.rs");

/// Rule — A missing document does not match. A present document is compared
/// with the exact expected document by the original equality port.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    requires stored_document_match_answers(expected, retained, same),
    ensures stored_document_match_result(expected, retained, same, matched),
))]
pub fn stored_document_matches<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    expected: &'a D,
    retained: Option<&'a D>,
    same: Same,
) -> bool {
    match retained {
        Some(actual) => same(expected, actual),
        None => false,
    }
}
