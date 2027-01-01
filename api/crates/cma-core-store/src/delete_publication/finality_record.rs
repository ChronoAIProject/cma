//! Interpret the stored finality BSON using its original field types.

use super::finality_shape::{delete_finality_shape, FinalityShape};
use mongodb::bson::Document;

// formal: core — Select the original stored Delete proof route. | BSON getters | Apply the exact string tag, field count and signed Int64 fence to the checked route. | delete_publication::finality_shape::delete_finality_shape
pub fn stored_delete_finality_shape(proof: &Document) -> FinalityShape {
    delete_finality_shape(
        proof.get_str("kind").ok(),
        proof.len(),
        proof.get_i64("sandbox_fence").ok(),
    )
}
