use cma_sandbox_adapter::hosted_attachment_ready::validated_retained_boundary as native_boundary;
use cma_sandbox_adapter::hosted_attachment_ready_policy::retained_ready_cursor;
use tokio_tungstenite::tungstenite::Message;

use super::{current_attachment_identity, pin_attachment_stream};
use crate::AdapterError;

// formal: blocked — Recheck the Ready stream and pin only the exact acknowledged boundary. | Tokio task-local and WebSocket Ready decoder | Pass the actual confirmation and Ready result to retained_ready_cursor, and pin only when it returns the original cursor. | hosted::provider_endpoint::tests::ready_retained_boundary_checks_the_pinned_stream_and_contiguous_cursor
pub(in crate::hosted) fn validate_attachment_ready(
    declaration: Message,
    validate_ready: impl FnOnce(Message) -> crate::Result<Option<uuid::Uuid>>,
) -> crate::Result<(Option<uuid::Uuid>, Option<u64>)> {
    let boundary = current_attachment_identity()
        .map(|identity| validated_retained_boundary(&declaration, identity.stream_id))
        .transpose()?;
    let stream = validate_ready(declaration)?;
    if let Some((confirmed_stream, first_cursor)) = boundary {
        let cursor = retained_ready_cursor(
            confirmed_stream.as_u128(),
            stream.map(|stream| stream.as_u128()),
            first_cursor,
        )
        .ok_or_else(|| {
            AdapterError::Rejected("runtime Ready changed the retained output stream".into())
        })?;
        pin_attachment_stream(confirmed_stream)?;
        return Ok((stream, Some(cursor)));
    }
    Ok((stream, None))
}

// formal: blocked — Project the actual WebSocket Text declaration. | Tungstenite Message | Apply the lower Ready decoder to text only. | hosted::provider_endpoint::tests::ready_retained_boundary_checks_the_pinned_stream_and_contiguous_cursor
pub(in crate::hosted) fn validated_retained_boundary(
    declaration: &Message,
    expected_stream: Option<uuid::Uuid>,
) -> crate::Result<(uuid::Uuid, u64)> {
    let text = match declaration {
        Message::Text(text) => Some(text.as_str()),
        _ => None,
    };
    native_boundary(text, expected_stream).map_err(Into::into)
}
