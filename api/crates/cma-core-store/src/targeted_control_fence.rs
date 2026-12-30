//! Retained output and resource fences for targeted Agent controls.

use std::future::Future;

use mongodb::bson::{Bson, Document};

pub mod rules;

use rules::{next_response_fence, resource_order, ResourceFence, ResponseFenceField};

// formal: core — Decode a strictly typed response fence before advancing it. | targeted_control_fence::rules::next_response_fence
pub fn advance_response_fence(row: &Document) -> Option<u64> {
    let value = match row.get("explicit_control_admission_fence") {
        None => ResponseFenceField::Absent,
        Some(Bson::Int64(value)) => ResponseFenceField::Integer(*value),
        _ => ResponseFenceField::Invalid,
    };
    next_response_fence(value)
}

// formal: core — Run the verified fence order and stop before the second write on failure. | targeted_control_fence::rules::resource_order
pub async fn fence_resources<P, E, F>(
    port: P,
    mut write: impl FnMut(P, ResourceFence) -> F,
) -> Result<(), E>
where
    F: Future<Output = Result<P, E>>,
{
    let (first, second) = resource_order();
    let port = write(port, first).await?;
    write(port, second).await.map(|_| ())
}
