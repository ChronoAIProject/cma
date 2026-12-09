//! Generated previews are observed presentation, never writable rich-embed payloads.
use super::RestError;
use crate::native_media::model::Presentation;
use cmaeg_discord::discord::presentation;
use serde_json::Value;
const SPOILER: u64 = 1 << 3;
const ANIMATED: u64 = 1 << 5;

pub(super) fn observe(
    message: &Value,
    attachment: &Value,
) -> Result<(Presentation, bool), RestError> {
    let flags = bits(message, "flags")?;
    let attachment_flags = bits(attachment, "flags")?;
    if flags & !((1 << 2) | (1 << 12)) != 0 || attachment_flags & !(SPOILER | ANIMATED) != 0 {
        return Err(RestError::Unknown);
    }
    if attachment["filename"]
        .as_str()
        .is_some_and(|name| name.starts_with("SPOILER_"))
        && attachment_flags & SPOILER == 0
    {
        return Err(RestError::Unknown);
    }
    let (embeds, mut eligible) = presentation::embeds(message).map_err(|_| RestError::Unknown)?;
    let presentation = Presentation::Discord {
        message_type: message["type"].as_u64().ok_or(RestError::Unknown)?,
        reply: presentation::reply(message).map_err(|_| RestError::Unknown)?,
        embeds,
        flags,
        attachment_flags,
    };
    eligible &= serde_json::to_vec(&presentation)
        .map_err(|_| RestError::Unknown)?
        .len()
        <= 32 * 1024;
    Ok((presentation, eligible))
}
pub(super) fn spoiler(presentation: Option<&Presentation>) -> Result<bool, RestError> {
    match presentation {
        Some(Presentation::Discord {
            attachment_flags, ..
        }) => Ok(attachment_flags & SPOILER != 0),
        None => Ok(false),
        _ => Err(RestError::Rejected),
    }
}
fn bits(value: &Value, key: &str) -> Result<u64, RestError> {
    value
        .get(key)
        .map_or(Ok(0), |v| v.as_u64().ok_or(RestError::Unknown))
}

pub(super) fn asset_metadata(value: &Value) -> Result<Option<Value>, RestError> {
    presentation::asset_metadata(value).map_err(|_| RestError::Unknown)
}
