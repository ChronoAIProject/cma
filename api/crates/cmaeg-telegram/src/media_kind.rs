//! Bot API media families, independent of the service's outbound-message types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Document,
    Audio,
    Video,
    Voice,
    Animation,
    Sticker,
}

impl MediaKind {
    pub fn field(self) -> &'static str {
        match self {
            Self::Photo => "photo",
            Self::Document => "document",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Voice => "voice",
            Self::Animation => "animation",
            Self::Sticker => "sticker",
        }
    }

    pub fn send_method(self) -> &'static str {
        match self {
            Self::Photo => "sendPhoto",
            Self::Document => "sendDocument",
            Self::Audio => "sendAudio",
            Self::Video => "sendVideo",
            Self::Voice => "sendVoice",
            Self::Animation => "sendAnimation",
            Self::Sticker => "sendSticker",
        }
    }

    pub fn editable_field(self) -> Option<&'static str> {
        match self {
            Self::Photo | Self::Document | Self::Audio | Self::Video => Some(self.field()),
            _ => None,
        }
    }
}
