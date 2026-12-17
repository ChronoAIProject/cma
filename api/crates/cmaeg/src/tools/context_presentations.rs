use cmaeg_tools::context::{self as pure, PresentationKind};
use serde::Serialize;
use utoipa::ToSchema;

/// Explicit native presentation profiles; ordinary audio/video keep their existing meaning.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NativePresentationProfile {
    pub kind: String,
    pub mime_types: Vec<String>,
    pub max_bytes: u64,
    pub caption: bool,
    pub profile: String,
    pub message_operations: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_attachments: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<bool>,
}

impl NativePresentationProfile {
    pub(super) fn discord_opus_voice() -> Self {
        pure::presentation(PresentationKind::DiscordOpusVoice, limits()).into()
    }
    pub(super) fn discord_voice() -> Self {
        pure::presentation(PresentationKind::DiscordPcmVoice, limits()).into()
    }
    pub(super) fn voice(caption: bool) -> Self {
        pure::presentation(PresentationKind::Voice { caption }, limits()).into()
    }
    pub(super) fn telegram() -> Vec<Self> {
        pure::telegram_presentations(limits())
            .into_iter()
            .map(Into::into)
            .collect()
    }
}

fn limits() -> pure::PresentationLimits {
    pure::PresentationLimits {
        max_outbound_bytes: crate::media::outbound::MAX_OUTBOUND_BYTES,
        discord_pcm_bytes: crate::discord::voice::MAX_BYTES as u64,
        static_sticker_bytes: crate::whatsapp::outbound::sticker::MAX_STATIC_BYTES as u64,
    }
}

impl From<pure::Presentation> for NativePresentationProfile {
    fn from(profile: pure::Presentation) -> Self {
        let pure::Presentation {
            kind,
            mime_types,
            max_bytes,
            caption,
            profile,
            message_operations,
            max_attachments,
            text,
        } = profile;
        Self {
            kind,
            mime_types,
            max_bytes,
            caption,
            profile,
            message_operations,
            max_attachments,
            text,
        }
    }
}
