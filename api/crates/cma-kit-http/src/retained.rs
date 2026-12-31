//! Keep read admission charged while a transport retains the returned bytes.
use std::convert::Infallible;

use axum::body::{Body, Bytes};
use futures_util::stream;
use tokio::sync::OwnedSemaphorePermit;

pub use crate::rules::{response_limit, response_permits};

// formal: blocked — Axum body polling and Bytes::from_owner govern when Tokio drops the permit for the checked retention mode. | retained_body_keeps_the_permit_with_the_final_byte_owner
pub fn body(bytes: Bytes, permit: OwnedSemaphorePermit, enabled: bool) -> Body {
    use crate::rules::RetentionMode;

    match crate::rules::retention_mode(enabled, bytes.is_empty()) {
        RetentionMode::Stream => Body::from_stream(stream::unfold(
            (Some(bytes), permit),
            |(bytes, permit)| async move {
                bytes.map(|bytes| (Ok::<_, Infallible>(bytes), (None, permit)))
            },
        )),
        RetentionMode::Release => {
            drop(permit);
            Body::empty()
        }
        RetentionMode::LastByteOwner => {
            // Bytes retains the permit through zero-copy clones and slices.
            Body::from(Bytes::from_owner(RetainedResponse {
                bytes,
                _permit: permit,
            }))
        }
    }
}

struct RetainedResponse {
    bytes: Bytes,
    _permit: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for RetainedResponse {
    // formal: core — Forward the complete slice borrowed from the retained byte owner. | rules::retained_byte_slice
    fn as_ref(&self) -> &[u8] {
        crate::rules::retained_byte_slice(self.bytes.as_ref())
    }
}
