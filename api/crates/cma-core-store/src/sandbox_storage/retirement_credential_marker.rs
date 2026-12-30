//! Decode the retained retirement credential issuance fence.

use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{validate_marker, IssuanceMarker, IssuanceMarkerDecision};

// formal: blocked — Project the raw BSON field's width and value for validate_marker.
pub fn require_accounted_marker(parent: &Document, accounted: bool) -> Result<(), &'static str> {
    let marker = match parent.get("credential_issuance_fence") {
        None => IssuanceMarker::Missing,
        Some(Bson::Int32(value)) => IssuanceMarker::Int32(*value),
        Some(Bson::Int64(value)) => IssuanceMarker::Int64(*value),
        Some(_) => IssuanceMarker::Other,
    };
    match validate_marker(marker, accounted) {
        IssuanceMarkerDecision::Allow => Ok(()),
        IssuanceMarkerDecision::MissingOriginalIntent => {
            Err("retirement credential issuance fence has no original intent")
        }
        IssuanceMarkerDecision::InvalidFence => Err("invalid retirement credential issuance fence"),
    }
}
