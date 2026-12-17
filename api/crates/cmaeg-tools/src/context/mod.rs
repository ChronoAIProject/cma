mod model;
mod profiles;
pub use model::{
    Baseline, Controls, NativeMediaBase, NativeMediaLimits, NativeTransport, Presentation,
    PresentationKind, PresentationLimits, RelayPlatform, Transport, VideoLimits, VideoProfile,
};
pub use profiles::{presentation, telegram_presentations, video_profile};

pub fn baseline(transport: Transport, relay_text_edits: bool) -> Baseline {
    let mut base = Baseline {
        edit: false,
        typing: false,
        buttons: "numbered_text",
        cards: "text",
        attachments: "link_text",
        max_text_chars: 4000,
    };
    match transport {
        Transport::Custom => {
            base.buttons = "json";
            base.cards = "json";
            base.attachments = "reference";
            base.max_text_chars = 32768;
        }
        Transport::Telegram
        | Transport::NativeTelegram
        | Transport::Relay(RelayPlatform::Telegram) => {
            base.edit = true;
            base.typing = matches!(transport, Transport::NativeTelegram);
            base.buttons = "inline_keyboard";
        }
        Transport::NativeDiscord => base.max_text_chars = 2000,
        Transport::NativeLark => base.max_text_chars = 6000,
        Transport::NativeWhatsapp => base.max_text_chars = 4096,
        Transport::Relay(platform) if relay_text_edits => match platform {
            RelayPlatform::Lark | RelayPlatform::Feishu => base.edit = true,
            RelayPlatform::Discord => {
                base.edit = true;
                base.max_text_chars = 2000;
            }
            RelayPlatform::Telegram | RelayPlatform::Other => {}
        },
        Transport::PlainText | Transport::Relay(_) => {}
    }
    base
}

pub fn native_media(
    transport: NativeTransport,
    enabled: bool,
    limits: NativeMediaLimits<'_>,
) -> Option<NativeMediaBase> {
    let supported = match transport {
        NativeTransport::Lark | NativeTransport::Whatsapp | NativeTransport::WhatsappGroup => {
            enabled
        }
        NativeTransport::Discord | NativeTransport::Telegram => true,
        NativeTransport::Relay { supported } => enabled && supported,
        NativeTransport::Other => false,
    };
    if !supported {
        return None;
    }
    let mut base = NativeMediaBase {
        kinds: ["image", "file", "audio", "video"].map(String::from).into(),
        sources: ["url", "base64"].map(String::from).into(),
        max_attachments: limits.max_attachments,
        max_inline_bytes: limits.max_inline_bytes,
        mime_types: None,
        max_total_bytes: None,
        max_image_bytes: None,
        max_caption_chars: None,
        sticker: false,
        video: false,
    };
    match transport {
        NativeTransport::Lark => {
            base.mime_types = Some(
                limits
                    .lark_mime_types
                    .iter()
                    .map(|mime| (*mime).into())
                    .collect(),
            );
            base.max_total_bytes = Some(limits.max_outbound_bytes);
            base.max_image_bytes = Some(limits.max_outbound_bytes);
            base.max_caption_chars = Some(0);
            base.video = true;
        }
        NativeTransport::Whatsapp | NativeTransport::WhatsappGroup => {
            base.kinds = ["image", "file", "audio", "sticker", "video"]
                .map(String::from)
                .into();
            base.mime_types = Some(
                limits
                    .whatsapp_mime_types
                    .iter()
                    .map(|mime| (*mime).into())
                    .collect(),
            );
            base.max_total_bytes = Some(limits.max_outbound_bytes);
            base.max_image_bytes = Some(limits.whatsapp_max_image_bytes);
            base.max_caption_chars = Some(1024);
            base.sticker = true;
            base.video = true;
            if matches!(transport, NativeTransport::WhatsappGroup) {
                base.kinds.retain(|kind| kind != "sticker");
                if let Some(mimes) = &mut base.mime_types {
                    mimes.retain(|mime| mime != "image/webp");
                }
                base.sticker = false;
            }
        }
        NativeTransport::Discord
        | NativeTransport::Telegram
        | NativeTransport::Relay { .. }
        | NativeTransport::Other => {}
    }
    Some(base)
}

pub fn single_controls(caption_max_chars: u32) -> Controls {
    Controls {
        kinds: None,
        max_attachments: 1,
        buttons: true,
        choices: true,
        caption_max_chars,
        update: false,
        replace_media: None,
        clear_media: None,
    }
}
