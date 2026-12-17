#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayPlatform {
    Telegram,
    Discord,
    Lark,
    Feishu,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Custom,
    Telegram,
    NativeTelegram,
    PlainText,
    NativeDiscord,
    NativeLark,
    NativeWhatsapp,
    Relay(RelayPlatform),
}
pub struct Baseline {
    pub edit: bool,
    pub typing: bool,
    pub buttons: &'static str,
    pub cards: &'static str,
    pub attachments: &'static str,
    pub max_text_chars: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeTransport {
    Lark,
    Whatsapp,
    WhatsappGroup,
    Discord,
    Telegram,
    Relay { supported: bool },
    Other,
}
pub struct NativeMediaLimits<'a> {
    pub max_attachments: usize,
    pub max_inline_bytes: usize,
    pub max_outbound_bytes: u64,
    pub whatsapp_max_image_bytes: u64,
    pub lark_mime_types: &'a [&'a str],
    pub whatsapp_mime_types: &'a [&'a str],
}
pub struct NativeMediaBase {
    pub kinds: Vec<String>,
    pub sources: Vec<String>,
    pub max_attachments: usize,
    pub max_inline_bytes: usize,
    pub mime_types: Option<Vec<String>>,
    pub max_total_bytes: Option<u64>,
    pub max_image_bytes: Option<u64>,
    pub max_caption_chars: Option<u32>,
    pub sticker: bool,
    pub video: bool,
}
pub struct Controls {
    pub kinds: Option<Vec<String>>,
    pub max_attachments: usize,
    pub buttons: bool,
    pub choices: bool,
    pub caption_max_chars: u32,
    pub update: bool,
    pub replace_media: Option<bool>,
    pub clear_media: Option<bool>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationKind {
    DiscordOpusVoice,
    DiscordPcmVoice,
    Voice { caption: bool },
}
pub struct PresentationLimits {
    pub max_outbound_bytes: u64,
    pub discord_pcm_bytes: u64,
    pub static_sticker_bytes: u64,
}
pub struct Presentation {
    pub kind: String,
    pub mime_types: Vec<String>,
    pub max_bytes: u64,
    pub caption: bool,
    pub profile: String,
    pub message_operations: bool,
    pub max_attachments: Option<usize>,
    pub text: Option<bool>,
}
pub struct VideoLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_frame_rate: u32,
    pub max_duration_ms: u32,
    pub max_samples: usize,
}
pub struct VideoProfile {
    pub video_codec: String,
    pub video_profile: String,
    pub audio_codec: String,
    pub max_audio_tracks: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub max_frame_rate: u32,
    pub max_duration_ms: u32,
    pub max_samples: usize,
    pub progressive_only: bool,
    pub max_slices_per_frame: u32,
    pub fast_start_required: bool,
}
