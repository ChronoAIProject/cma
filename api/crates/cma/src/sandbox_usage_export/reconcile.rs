use super::*;
use crate::store::sandbox_usage_export::CaptureStore;
use cma_usage::usage_export::integer;

pub(super) async fn inspect_cursor(
    store: &CaptureStore,
    event: &FrozenUsageEvent,
    cursor: &Cursor,
) -> Result<(), TransportError> {
    let sequence = cursor.validate(&event.stream_id)?;
    for (sequence, digest) in [
        (sequence, cursor.head_digest.as_ref()),
        (
            integer(&cursor.validated_sequence)?,
            cursor.validated_head_digest.as_ref(),
        ),
    ] {
        let Some(digest) = digest else { continue };
        let local = store
            .event_digest(&event.stream_id, sequence)
            .await
            .map_err(|_| TransportError::Unavailable)?;
        if local.as_ref() != Some(digest) {
            return Err(TransportError::Conflict);
        }
    }
    Ok(())
}
