//! Adapts retained service presentation records to the Telegram protocol.
use super::{protocol::media_kind, Error};
use crate::native_media::model::{CaptionEntity, Presentation};
use cmaeg_core::message::NativeMediaKind;
use cmaeg_telegram::presentation as protocol;
use serde_json::Value;

pub(super) fn retained(value: protocol::Presentation) -> Presentation {
    Presentation::Telegram {
        entities: value
            .entities
            .into_iter()
            .map(|entity| CaptionEntity {
                r#type: entity.r#type,
                offset: entity.offset,
                length: entity.length,
            })
            .collect(),
        caption_above: value.caption_above,
        spoiler: value.spoiler,
    }
}

pub(super) fn apply(
    payload: &mut Value,
    presentation: Option<&Presentation>,
    replace_caption: bool,
    replacement: bool,
    kind: NativeMediaKind,
) -> Result<(), Error> {
    let presentation = match presentation {
        None => None,
        Some(Presentation::Telegram {
            entities,
            caption_above,
            spoiler,
        }) => Some(protocol::Presentation {
            entities: entities
                .iter()
                .map(|entity| protocol::CaptionEntity {
                    r#type: entity.r#type.clone(),
                    offset: entity.offset,
                    length: entity.length,
                })
                .collect(),
            caption_above: *caption_above,
            spoiler: *spoiler,
        }),
        Some(_) => return Err(Error::Rejected),
    };
    protocol::apply(
        payload,
        presentation.as_ref(),
        replace_caption,
        replacement,
        media_kind(kind),
    )
}
