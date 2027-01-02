//! Qualify readable forward provider permits.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_rules_spec.rs");

// Rule — A missing or wrong-shape permit has the original conflict; a readable document returns the exact decode result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires document matches Ok(document) ==> one_provider_answer(decode, document),
    ensures decoded_forward_provider_permit_result(document, &missing, decode, &result),
))]
pub fn decode_forward_permit_observation<Document, Permit, DocumentError, Error>(
    document: Result<Document, DocumentError>,
    missing: Error,
    decode: impl FnOnce(Document) -> Result<Permit, Error>,
) -> Result<Permit, Error> {
    match document {
        Ok(document) => decode(document),
        Err(_) => Err(missing),
    }
}
