//! Decode the retained retirement credential issuance fence.

use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{require_original_issuance, IssuanceMarker};

// formal: core — Supply the actual stored issuance field and the caller's original intent observation. | BSON Document | Keep the original signed numeric width, missing field and exact refusal text. | sandbox_storage::retirement_credential_marker::rules::require_original_issuance
pub fn require_accounted_marker(parent: &Document, accounted: bool) -> Result<(), &'static str> {
    let marker = match parent.get("credential_issuance_fence") {
        None => IssuanceMarker::Missing,
        Some(Bson::Int32(value)) => IssuanceMarker::Int32(*value),
        Some(Bson::Int64(value)) => IssuanceMarker::Int64(*value),
        Some(_) => IssuanceMarker::Other,
    };
    require_original_issuance(marker, accounted)
}
