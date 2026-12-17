//! Adapt authenticated relay attachment facts and record normalization telemetry.
use super::attachments::RelayAttachments;
use crate::telemetry::names;
pub(super) use cmaeg_lark::relay_media::{lark_key, LarkMedia};
use cmaeg_lark::relay_media::{Correlation, MediaItem};
use serde_json::Value;

const SOURCE: &str = "nyxid_relay";

pub(super) fn extract(
    message_type: &str,
    content: &Value,
    envelope: &RelayAttachments,
) -> Option<LarkMedia> {
    let media = cmaeg_lark::relay_media::extract(
        message_type,
        content,
        envelope.kept.iter().map(|item| MediaItem {
            index: item.index,
            image_key: item.attachment.image_key.as_deref(),
            file_key: item.attachment.file_key.as_deref(),
            filename: item.attachment.filename.as_deref(),
            mime_type: item.attachment.mime_type.as_deref(),
            size_bytes: item.attachment.size_bytes,
        }),
    )?;
    match media.correlation {
        Correlation::InvalidLocator => {
            metrics::counter!(
                names::MEDIA_ITEMS, names::SOURCE => SOURCE,
                names::KIND => media.nyxid_type, names::OUTCOME => "invalid_locator"
            )
            .increment(1);
        }
        correlation => {
            let outcome = if correlation == Correlation::Matched {
                "matched"
            } else {
                "unmatched"
            };
            metrics::counter!(names::MEDIA_RELAY_CORRELATION, names::OUTCOME => outcome)
                .increment(1);
        }
    }
    for field in media.repairs.fields() {
        metrics::counter!(names::MEDIA_FACTS_REPAIRED, names::SOURCE => SOURCE, names::FIELD => field)
            .increment(1);
    }
    metrics::counter!(
        names::MEDIA_ITEMS, names::SOURCE => SOURCE,
        names::KIND => media.nyxid_type, names::OUTCOME => "extracted"
    )
    .increment(1);
    Some(media)
}

#[cfg(test)]
#[path = "lark_media_tests.rs"]
mod tests;
