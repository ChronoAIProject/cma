//! Keep small reads inline. Only encode larger responses when the body is polled.
use axum::{
    body::Body,
    http::header,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Clone, Copy)]
pub struct ConversationBytes(pub usize);

impl ConversationBytes {
    pub const INLINE: usize = 64 * 1024;
}

pub(super) fn json(value: impl Serialize + Send + 'static) -> Response {
    // Keep up to the inline reservation while measuring escaped JSON. Large
    // payloads get their full allocation only when the middleware polls them.
    let mut output = Measured {
        bytes: Vec::with_capacity(128),
        length: 0,
    };
    if serde_json::to_writer(&mut output, &value).is_err() {
        return super::super::HttpProblem::RequestBudgetUnavailable.into_response();
    }
    let length = output.length;
    let body = if length <= ConversationBytes::INLINE {
        Body::from(output.bytes)
    } else {
        Body::from_stream(futures_util::stream::once(async move {
            let mut bytes = Vec::with_capacity(length);
            serde_json::to_writer(&mut bytes, &value).map(|_| bytes)
        }))
    };
    let mut response = ([(header::CONTENT_TYPE, "application/json")], body).into_response();
    response.extensions_mut().insert(ConversationBytes(length));
    response
}

struct Measured {
    bytes: Vec<u8>,
    length: usize,
}

impl Write for Measured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.length = self.length.saturating_add(bytes.len());
        if self.length <= ConversationBytes::INLINE {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, HttpBody};

    #[tokio::test]
    async fn measured_bytes_match_inline_and_deferred_escaped_json() {
        for value in [
            "a".repeat(ConversationBytes::INLINE - 2),
            "a".repeat(ConversationBytes::INLINE - 1),
            "\n\"\u{4e2d}\u{6587}".repeat(20_000),
        ] {
            let expected = serde_json::to_vec(&value).unwrap();
            let response = json(value);
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(
                response.extensions().get::<ConversationBytes>().unwrap().0,
                expected.len()
            );
            assert_eq!(
                response.body().size_hint().exact().is_some(),
                expected.len() <= ConversationBytes::INLINE
            );
            assert_eq!(
                to_bytes(response.into_body(), expected.len())
                    .await
                    .unwrap(),
                expected
            );
        }
    }
}
