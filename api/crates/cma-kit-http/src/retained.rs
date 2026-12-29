//! Keep read admission charged while a transport retains the returned bytes.
use std::convert::Infallible;

use axum::body::{Body, Bytes};
use futures_util::stream;
use tokio::sync::OwnedSemaphorePermit;

// formal: blocked — Hold the permit for the selected body or final byte owner. The transport retention contract is open. | serving::tests::http1_response_in_progress_finishes_before_its_aged_connection_closes
pub fn body(bytes: Bytes, permit: OwnedSemaphorePermit, enabled: bool) -> Body {
    if !enabled {
        return Body::from_stream(stream::unfold(
            (Some(bytes), permit),
            |(bytes, permit)| async move {
                bytes.map(|bytes| (Ok::<_, Infallible>(bytes), (None, permit)))
            },
        ));
    }
    if bytes.is_empty() {
        drop(permit);
        return Body::empty();
    }
    // Body EOF/drop may precede transport completion. Bytes owns the permit,
    // including across zero-copy clones/slices, until the final owner drops.
    Body::from(Bytes::from_owner(RetainedResponse {
        bytes,
        _permit: permit,
    }))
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
