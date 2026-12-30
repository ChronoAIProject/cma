//! Keep read admission charged while a transport retains the returned bytes.
use std::convert::Infallible;

use axum::body::{Body, Bytes};
use futures_util::stream;
use tokio::sync::OwnedSemaphorePermit;

pub use crate::rules::{response_limit, response_permits};

// formal: blocked — Axum body polling and Bytes::from_owner govern when Tokio drops the permit for the checked retention mode. | serving::tests::http1_response_in_progress_finishes_before_its_aged_connection_closes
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
    // formal: no decision — Borrow the retained bytes as a slice.
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
