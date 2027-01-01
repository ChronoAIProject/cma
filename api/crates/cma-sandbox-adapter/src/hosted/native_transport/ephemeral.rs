//! Drive one unpooled connection and read only the original allowed response body.

use cma_runtime_wire::desktop_ownership::wire::desktop_refusal_state;
use http_body_util::BodyExt as _;

use super::native_http_observation::NativeHttpObservation;
use super::provider_http::MUTATION_REFUSAL_BYTES;
use super::provider_http_policy::{control_body_chunk_allowed, control_body_length_allowed};

pub use super::ephemeral_policy::{native_reply_read, NativeReplyRead};

pub struct SentNativeHttp {
    pub status: http::StatusCode,
    pub bytes: Vec<u8>,
    pub content_type: Option<http::HeaderValue>,
    pub desktop_state: Option<&'static str>,
}

// formal: blocked — Read only the body authorized by the exact status and mutation expectation. | Hyper HTTP headers and body stream | Pass the actual length and every data chunk to the original limit rules. Refusals without a mutation decoder expose no body bytes. | native_http_exchange::native_reply_bounds_each_route
pub async fn read_native_response<E>(
    response: http::Response<hyper::body::Incoming>,
    mutation: bool,
    accepts_content_type: bool,
    limit: usize,
    on_read_error: impl Fn(&hyper::Error) -> E,
    too_large: impl FnOnce() -> E,
) -> Result<SentNativeHttp, E> {
    let status = response.status();
    let plan = native_reply_read(status.as_u16(), mutation, limit, MUTATION_REFUSAL_BYTES);
    let NativeReplyRead::Body(limit) = plan else {
        let desktop_state = match plan {
            NativeReplyRead::DesktopRefusal => desktop_refusal_state(response.headers()),
            _ => None,
        };
        return Ok(SentNativeHttp {
            status,
            bytes: Vec::new(),
            content_type: None,
            desktop_state,
        });
    };
    let declared = response
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if !control_body_length_allowed(declared, limit) {
        NativeHttpObservation::record_oversized();
        return Err(too_large());
    }
    let content_type = accepts_content_type
        .then(|| response.headers().get(http::header::CONTENT_TYPE).cloned())
        .flatten();
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|error| on_read_error(&error))?;
        if let Some(data) = frame.data_ref() {
            if !control_body_chunk_allowed(bytes.len(), data.len(), limit) {
                NativeHttpObservation::record_oversized();
                return Err(too_large());
            }
            bytes.extend_from_slice(data);
        }
    }
    Ok(SentNativeHttp {
        status,
        bytes,
        content_type,
        desktop_state: None,
    })
}

// formal: blocked — Drive the original connection and operation in the same poll order. | Tokio pinning and Future poll | A finished connection is never polled again, and the operation's original result is returned unchanged. | native_http_exchange::connection_completion_runs_the_operation_again
pub async fn drive_connection<C, F, T>(connection: C, operation: F) -> T
where
    C: std::future::Future,
    F: std::future::Future<Output = T>,
{
    use std::task::Poll;

    tokio::pin!(connection);
    tokio::pin!(operation);
    let mut connection_done = false;
    std::future::poll_fn(|cx| {
        if !connection_done && connection.as_mut().poll(cx).is_ready() {
            connection_done = true;
        }
        if let Poll::Ready(output) = operation.as_mut().poll(cx) {
            return Poll::Ready(output);
        }
        if !connection_done && connection.as_mut().poll(cx).is_ready() {
            connection_done = true;
            if let Poll::Ready(output) = operation.as_mut().poll(cx) {
                return Poll::Ready(output);
            }
        }
        Poll::Pending
    })
    .await
}
