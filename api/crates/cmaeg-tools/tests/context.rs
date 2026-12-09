use cmaeg_tools::context::*;

#[test]
fn baseline_transports_preserve_all_six_fields() {
    for (transport, edit, typing, buttons, cards, attachments, limit) in [
        (
            Transport::Custom,
            false,
            false,
            "json",
            "json",
            "reference",
            32768,
        ),
        (
            Transport::Telegram,
            true,
            false,
            "inline_keyboard",
            "text",
            "link_text",
            4000,
        ),
        (
            Transport::NativeTelegram,
            true,
            true,
            "inline_keyboard",
            "text",
            "link_text",
            4000,
        ),
        (
            Transport::PlainText,
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            4000,
        ),
        (
            Transport::NativeDiscord,
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            2000,
        ),
        (
            Transport::NativeLark,
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            6000,
        ),
        (
            Transport::NativeWhatsapp,
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            4096,
        ),
    ] {
        for enabled in [false, true] {
            let base = baseline(transport, enabled);
            assert_eq!(
                (
                    base.edit,
                    base.typing,
                    base.buttons,
                    base.cards,
                    base.attachments,
                    base.max_text_chars
                ),
                (edit, typing, buttons, cards, attachments, limit),
                "{transport:?}/{enabled}"
            );
        }
    }
}

#[test]
fn relay_edits_only_change_the_supported_platforms() {
    for (platform, edit_off, edit_on, limit_on, buttons) in [
        (RelayPlatform::Telegram, true, true, 4000, "inline_keyboard"),
        (RelayPlatform::Discord, false, true, 2000, "numbered_text"),
        (RelayPlatform::Lark, false, true, 4000, "numbered_text"),
        (RelayPlatform::Feishu, false, true, 4000, "numbered_text"),
        (RelayPlatform::Other, false, false, 4000, "numbered_text"),
    ] {
        for enabled in [false, true] {
            let base = baseline(Transport::Relay(platform), enabled);
            assert_eq!(base.edit, if enabled { edit_on } else { edit_off });
            assert_eq!(base.max_text_chars, if enabled { limit_on } else { 4000 });
            assert!(!base.typing);
            assert_eq!(
                (base.buttons, base.cards, base.attachments),
                (buttons, "text", "link_text")
            );
        }
    }
}

fn limits() -> NativeMediaLimits<'static> {
    NativeMediaLimits {
        max_attachments: 7,
        max_inline_bytes: 123,
        max_outbound_bytes: 456,
        whatsapp_max_image_bytes: 89,
        lark_mime_types: &["image/png", "audio/mpeg"],
        whatsapp_mime_types: &["image/jpeg", "image/webp", "video/mp4"],
    }
}

#[test]
fn native_media_support_respects_transport_and_enable_flag() {
    for (transport, off, on) in [
        (NativeTransport::Lark, false, true),
        (NativeTransport::Whatsapp, false, true),
        (NativeTransport::WhatsappGroup, false, true),
        (NativeTransport::Discord, true, true),
        (NativeTransport::Telegram, true, true),
        (NativeTransport::Relay { supported: true }, false, true),
        (NativeTransport::Relay { supported: false }, false, false),
        (NativeTransport::Other, false, false),
    ] {
        for (enabled, expected) in [(false, off), (true, on)] {
            let base = native_media(transport, enabled, limits());
            assert_eq!(base.is_some(), expected, "{transport:?}/{enabled}");
            if let Some(base) = base {
                assert_eq!(base.sources, ["url", "base64"]);
                assert_eq!((base.max_attachments, base.max_inline_bytes), (7, 123));
            }
        }
    }
}

#[test]
fn native_media_limits_mimes_and_group_stickers_are_exact() {
    let lark = native_media(NativeTransport::Lark, true, limits()).unwrap();
    assert_eq!(lark.kinds, ["image", "file", "audio", "video"]);
    assert_eq!(lark.mime_types.unwrap(), ["image/png", "audio/mpeg"]);
    assert_eq!(
        (
            lark.max_total_bytes,
            lark.max_image_bytes,
            lark.max_caption_chars
        ),
        (Some(456), Some(456), Some(0))
    );
    assert!(!lark.sticker && lark.video);
    let whatsapp = native_media(NativeTransport::Whatsapp, true, limits()).unwrap();
    assert_eq!(
        whatsapp.kinds,
        ["image", "file", "audio", "sticker", "video"]
    );
    assert_eq!(
        whatsapp.mime_types.unwrap(),
        ["image/jpeg", "image/webp", "video/mp4"]
    );
    assert_eq!(
        (
            whatsapp.max_total_bytes,
            whatsapp.max_image_bytes,
            whatsapp.max_caption_chars
        ),
        (Some(456), Some(89), Some(1024))
    );
    assert!(whatsapp.sticker && whatsapp.video);
    let group = native_media(NativeTransport::WhatsappGroup, true, limits()).unwrap();
    assert_eq!(group.kinds, ["image", "file", "audio", "video"]);
    assert_eq!(group.mime_types.unwrap(), ["image/jpeg", "video/mp4"]);
    assert_eq!(
        (
            group.max_total_bytes,
            group.max_image_bytes,
            group.max_caption_chars
        ),
        (Some(456), Some(89), Some(1024))
    );
    assert!(!group.sticker && group.video);
    for transport in [
        NativeTransport::Discord,
        NativeTransport::Telegram,
        NativeTransport::Relay { supported: true },
    ] {
        let base = native_media(transport, true, limits()).unwrap();
        assert_eq!(base.kinds, ["image", "file", "audio", "video"]);
        assert!(base.mime_types.is_none());
        assert_eq!(
            (
                base.max_total_bytes,
                base.max_image_bytes,
                base.max_caption_chars
            ),
            (None, None, None)
        );
        assert!(!base.sticker && !base.video);
    }
}

#[test]
fn single_controls_keep_omission_and_update_defaults() {
    for caption_max_chars in [0, 1024, u32::MAX] {
        let controls = single_controls(caption_max_chars);
        assert!(controls.kinds.is_none());
        assert_eq!(controls.max_attachments, 1);
        assert!(controls.buttons && controls.choices);
        assert_eq!(controls.caption_max_chars, caption_max_chars);
        assert!(!controls.update);
        assert_eq!((controls.replace_media, controls.clear_media), (None, None));
    }
}

fn presentation_limits() -> PresentationLimits {
    PresentationLimits {
        max_outbound_bytes: 101,
        discord_pcm_bytes: 202,
        static_sticker_bytes: 303,
    }
}

#[test]
fn voice_profiles_preserve_literal_descriptions_and_restrictions() {
    for (kind, mime, bytes, caption, max_attachments, text, description) in [
        (PresentationKind::DiscordOpusVoice, "audio/ogg", 101, false, Some(1), Some(false), "One complete mono Opus Ogg stream, 0.1 to less than 120 seconds; uploaded unchanged; duration and waveform derived with the shared sandboxed decoder; no text or blocks"),
        (PresentationKind::DiscordPcmVoice, "audio/wav", 202, false, Some(1), Some(false), "Canonical mono signed 16-bit little-endian PCM WAV at 16kHz, 0.1–120 seconds; one attachment, no text or blocks; complete waveform derived from samples"),
        (PresentationKind::Voice { caption: true }, "audio/ogg", 101, true, None, None, "One complete mono Opus Ogg stream; no transcoding"),
        (PresentationKind::Voice { caption: false }, "audio/ogg", 101, false, None, None, "One complete mono Opus Ogg stream; no transcoding"),
    ] {
        let profile = presentation(kind, presentation_limits());
        assert_eq!(profile.kind, "voice");
        assert_eq!(profile.mime_types, [mime]);
        assert_eq!(profile.max_bytes, bytes);
        assert_eq!(profile.caption, caption);
        assert_eq!((profile.max_attachments, profile.text), (max_attachments, text));
        assert_eq!(profile.profile, description);
        assert!(!profile.message_operations);
    }
}

#[test]
fn telegram_profiles_keep_order_mimes_and_every_description_byte() {
    let profiles = telegram_presentations(presentation_limits());
    assert_eq!(
        profiles.iter().map(|p| p.kind.as_str()).collect::<Vec<_>>(),
        ["voice", "animation", "sticker"]
    );
    let expected = [
        (
            vec!["audio/ogg"],
            101,
            true,
            "One complete mono Opus Ogg stream; no transcoding",
        ),
        (
            vec!["image/gif", "video/mp4"],
            101,
            true,
            "GIF: at most 1920x1080 and 256 frames; MP4: bounded Baseline H.264 without audio",
        ),
        (
            vec!["image/webp"],
            303,
            false,
            "Static WebP, exactly 512x512; animated WebP, TGS and WebM are unsupported",
        ),
    ];
    for (profile, (mimes, bytes, caption, description)) in profiles.into_iter().zip(expected) {
        assert_eq!(profile.mime_types, mimes);
        assert_eq!(profile.max_bytes, bytes);
        assert_eq!(profile.caption, caption);
        assert_eq!(profile.profile, description);
        assert!(!profile.message_operations);
        assert_eq!((profile.max_attachments, profile.text), (None, None));
    }
}

#[test]
fn video_profile_uses_injected_numeric_limits_and_fixed_codec_policy() {
    let p = video_profile(VideoLimits {
        max_width: 111,
        max_height: 222,
        max_frame_rate: 33,
        max_duration_ms: 444,
        max_samples: 555,
    });
    assert_eq!(
        (
            p.video_codec.as_str(),
            p.video_profile.as_str(),
            p.audio_codec.as_str()
        ),
        ("h264", "baseline", "aac_lc")
    );
    assert_eq!(
        (
            p.max_width,
            p.max_height,
            p.max_frame_rate,
            p.max_duration_ms,
            p.max_samples
        ),
        (111, 222, 33, 444, 555)
    );
    assert_eq!((p.max_audio_tracks, p.max_slices_per_frame), (1, 1));
    assert!(p.progressive_only && p.fast_start_required);
}
