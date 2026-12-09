use super::model::{Presentation, PresentationKind, PresentationLimits, VideoLimits, VideoProfile};

pub fn presentation(kind: PresentationKind, limits: PresentationLimits) -> Presentation {
    match kind {
        PresentationKind::DiscordOpusVoice => Presentation {
            kind: "voice".into(), mime_types: vec!["audio/ogg".into()],
            max_bytes: limits.max_outbound_bytes,
            caption: false, max_attachments: Some(1), text: Some(false),
            profile: "One complete mono Opus Ogg stream, 0.1 to less than 120 seconds; uploaded unchanged; duration and waveform derived with the shared sandboxed decoder; no text or blocks".into(),
            message_operations: false,
        },
        PresentationKind::DiscordPcmVoice => Presentation {
            kind: "voice".into(), mime_types: vec!["audio/wav".into()],
            max_bytes: limits.discord_pcm_bytes,
            caption: false, max_attachments: Some(1), text: Some(false),
            profile: "Canonical mono signed 16-bit little-endian PCM WAV at 16kHz, 0.1–120 seconds; one attachment, no text or blocks; complete waveform derived from samples".into(),
            message_operations: false,
        },
        PresentationKind::Voice { caption } => Presentation {
            kind: "voice".into(),
            mime_types: vec!["audio/ogg".into()],
            max_bytes: limits.max_outbound_bytes,
            caption,
            profile: "One complete mono Opus Ogg stream; no transcoding".into(),
            message_operations: false,
            max_attachments: None,
            text: None,
        },
    }
}

pub fn telegram_presentations(limits: PresentationLimits) -> Vec<Presentation> {
    vec![
        presentation(
            PresentationKind::Voice { caption: true },
            PresentationLimits { ..limits },
        ),
        Presentation {
            kind: "animation".into(),
            mime_types: vec!["image/gif".into(), "video/mp4".into()],
            max_bytes: limits.max_outbound_bytes,
            caption: true,
            profile:
                "GIF: at most 1920x1080 and 256 frames; MP4: bounded Baseline H.264 without audio"
                    .into(),
            message_operations: false,
            max_attachments: None,
            text: None,
        },
        Presentation {
            kind: "sticker".into(),
            mime_types: vec!["image/webp".into()],
            max_bytes: limits.static_sticker_bytes,
            caption: false,
            profile: "Static WebP, exactly 512x512; animated WebP, TGS and WebM are unsupported"
                .into(),
            message_operations: false,
            max_attachments: None,
            text: None,
        },
    ]
}

pub fn video_profile(limits: VideoLimits) -> VideoProfile {
    VideoProfile {
        video_codec: "h264".into(),
        video_profile: "baseline".into(),
        audio_codec: "aac_lc".into(),
        max_audio_tracks: 1,
        max_width: limits.max_width,
        max_height: limits.max_height,
        max_frame_rate: limits.max_frame_rate,
        max_duration_ms: limits.max_duration_ms,
        max_samples: limits.max_samples,
        progressive_only: true,
        max_slices_per_frame: 1,
        fast_start_required: true,
    }
}
