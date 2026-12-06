use super::super::{
    media::{MediaControlsCapabilities, NativePresentationProfile},
    NativeMediaCapabilities, NativeVideoCapabilities,
};
use super::*;
use cmaeg_core::{
    activity::SourceKind,
    channel::{LarkRegion, NativeLarkIdentity},
};
use serde_json::{json, to_value};
use utoipa::ToSchema;

#[test]
fn every_baseline_keeps_optional_capabilities_absent_on_the_wire() {
    for (capabilities, edit, typing, buttons, cards, attachments, max_text_chars) in [
        (
            Capabilities::custom(),
            false,
            false,
            "json",
            "json",
            "reference",
            32768,
        ),
        (
            Capabilities::telegram(),
            true,
            false,
            "inline_keyboard",
            "text",
            "link_text",
            4000,
        ),
        (
            Capabilities::native_telegram(),
            true,
            true,
            "inline_keyboard",
            "text",
            "link_text",
            4000,
        ),
        (
            Capabilities::plain_text(),
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            4000,
        ),
        (
            Capabilities::native_discord(),
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            2000,
        ),
        (
            Capabilities::native_lark(),
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            6000,
        ),
        (
            Capabilities::native_whatsapp(),
            false,
            false,
            "numbered_text",
            "text",
            "link_text",
            4096,
        ),
    ] {
        assert_eq!(
            to_value(capabilities).unwrap(),
            json!({
                "edit":edit, "typing":typing, "buttons":buttons, "cards":cards,
                "attachments":attachments, "max_text_chars":max_text_chars,
            })
        );
    }
    assert_eq!(Capabilities::name(), "Capabilities");
    assert_eq!(NativeMediaCapabilities::name(), "NativeMediaCapabilities");
    assert_eq!(
        MediaControlsCapabilities::name(),
        "MediaControlsCapabilities"
    );
    assert_eq!(
        NativePresentationProfile::name(),
        "NativePresentationProfile"
    );
    assert_eq!(NativeVideoCapabilities::name(), "NativeVideoCapabilities");
}

#[test]
fn every_relay_platform_maps_edits_and_limits() {
    for (platform, edits_on, max_on) in [
        (Platform::Telegram, true, 4000),
        (Platform::Discord, true, 2000),
        (Platform::Lark, true, 4000),
        (Platform::Feishu, true, 4000),
        (Platform::Slack, false, 4000),
        (Platform::Whatsapp, false, 4000),
    ] {
        let off = Capabilities::relay(platform);
        assert_eq!(
            to_value(&off).unwrap(),
            to_value(Capabilities::relay_with_text_edits(platform, false)).unwrap()
        );
        assert_eq!(off.edit, platform == Platform::Telegram);
        assert_eq!(off.max_text_chars, 4000);
        let on = Capabilities::relay_with_text_edits(platform, true);
        assert_eq!((on.edit, on.max_text_chars), (edits_on, max_on));
        assert_eq!(on.buttons, off.buttons);
        assert_eq!(to_value(on).unwrap().as_object().unwrap().len(), 6);
    }
}

#[test]
fn source_mapping_keeps_lark_and_whatsapp_on_their_separate_constructors() {
    let sources = [
        (
            SourceKind::Discord {
                bot_id: "fixture".into(),
            },
            true,
            true,
        ),
        (
            SourceKind::Telegram {
                platform: Platform::Telegram,
                bot_id: "1".into(),
            },
            true,
            true,
        ),
        (
            SourceKind::NativeLark(NativeLarkIdentity {
                region: LarkRegion::Lark,
                app_id: "cli_fixture".into(),
                tenant_key: "tenant_fixture".into(),
                bot_open_id: "ou_fixture".into(),
            }),
            false,
            false,
        ),
        (
            SourceKind::Whatsapp {
                app_id: "1".into(),
                waba_id: "2".into(),
                phone_number_id: "3".into(),
            },
            false,
            false,
        ),
        (
            SourceKind::Github {
                app_ref: "fixture".into(),
                installation_id: 1,
                repository_id: 2,
            },
            false,
            false,
        ),
        (SourceKind::Custom, false, false),
    ];
    for (source, off, on) in sources {
        for (enabled, expected) in [(false, off), (true, on)] {
            assert_eq!(
                NativeMediaCapabilities::for_source(&source, enabled).is_some(),
                expected
            );
        }
    }
    for platform in [
        Platform::Telegram,
        Platform::Discord,
        Platform::Lark,
        Platform::Feishu,
        Platform::Slack,
        Platform::Whatsapp,
    ] {
        let source = SourceKind::NyxidRelay {
            platform,
            route_id: "fixture".into(),
        };
        assert!(NativeMediaCapabilities::for_source(&source, false).is_none());
        assert_eq!(
            NativeMediaCapabilities::for_source(&source, true).is_some(),
            platform != Platform::Slack
        );
    }
}

#[test]
fn media_dto_adapters_keep_limits_optional_fields_and_sticker_profiles() {
    let common = NativeMediaCapabilities::for_source(
        &SourceKind::Discord {
            bot_id: "fixture".into(),
        },
        false,
    )
    .unwrap();
    assert_eq!(
        to_value(common).unwrap(),
        json!({
            "kinds":["image","file","audio","video"], "sources":["url","base64"],
            "max_attachments":cmaeg_core::message::MAX_NATIVE_ATTACHMENTS,
            "max_inline_bytes":cmaeg_core::message::MAX_NATIVE_INLINE_BYTES,
        })
    );
    let lark = to_value(NativeMediaCapabilities::native_lark()).unwrap();
    assert_eq!(
        lark["mime_types"],
        json!(crate::native_lark::outbound::MIME_TYPES)
    );
    assert_eq!(
        lark["max_total_bytes"],
        crate::media::outbound::MAX_OUTBOUND_BYTES
    );
    assert_eq!(
        lark["max_image_bytes"],
        crate::media::outbound::MAX_OUTBOUND_BYTES
    );
    assert_eq!(lark["max_caption_chars"], 0);
    assert!(lark.get("sticker").is_none());
    let whatsapp = to_value(NativeMediaCapabilities::native_whatsapp()).unwrap();
    assert_eq!(
        whatsapp["mime_types"],
        json!(crate::whatsapp::outbound::MIME_TYPES)
    );
    assert_eq!(
        whatsapp["max_image_bytes"],
        crate::whatsapp::outbound::MAX_IMAGE_BYTES as u64
    );
    assert_eq!(
        whatsapp["sticker"],
        to_value(crate::tools::NativeStickerCapabilities::whatsapp()).unwrap()
    );
    let group = to_value(NativeMediaCapabilities::native_whatsapp_group()).unwrap();
    let mut expected = whatsapp.clone();
    expected["kinds"]
        .as_array_mut()
        .unwrap()
        .retain(|kind| kind != "sticker");
    expected["mime_types"]
        .as_array_mut()
        .unwrap()
        .retain(|mime| mime != "image/webp");
    expected.as_object_mut().unwrap().remove("sticker");
    assert_eq!(group, expected);
    for value in [&lark, &whatsapp, &group] {
        for field in ["presentation_profiles", "albums", "controls"] {
            assert!(value.get(field).is_none());
        }
        assert_eq!(
            value["video"],
            to_value(NativeVideoCapabilities::bounded_baseline()).unwrap()
        );
    }
    assert_eq!(
        to_value(MediaControlsCapabilities::single(123)).unwrap(),
        json!({
            "max_attachments":1,"buttons":true,"choices":true,"caption_max_chars":123,"update":false,
        })
    );
}

#[test]
fn presentation_and_video_adapters_keep_owner_limits_and_serde_omissions() {
    for (max_attachments, text) in [(None, None), (Some(1), Some(false))] {
        let profile: NativePresentationProfile = pure::Presentation {
            kind: "voice".into(),
            mime_types: vec!["audio/ogg".into()],
            max_bytes: 123,
            caption: false,
            profile: "fixture profile".into(),
            message_operations: false,
            max_attachments,
            text,
        }
        .into();
        let mut expected = json!({"kind":"voice", "mime_types":["audio/ogg"],
            "max_bytes":123, "caption":false, "profile":"fixture profile", "message_operations":false});
        if let Some(limit) = max_attachments {
            expected["max_attachments"] = limit.into();
        }
        if let Some(text) = text {
            expected["text"] = text.into();
        }
        assert_eq!(to_value(profile).unwrap(), expected);
    }
    use crate::media::outbound_profiles::video;
    let profile = to_value(NativeVideoCapabilities::bounded_baseline()).unwrap();
    assert_eq!(
        profile,
        json!({
            "video_codec":"h264", "video_profile":"baseline", "audio_codec":"aac_lc", "max_audio_tracks":1,
            "max_width":video::MAX_WIDTH, "max_height":video::MAX_HEIGHT, "max_frame_rate":video::MAX_FRAME_RATE,
            "max_duration_ms":video::MAX_DURATION_MS, "max_samples":video::MAX_SAMPLES,
            "progressive_only":true, "max_slices_per_frame":1, "fast_start_required":true,
        })
    );
    assert_eq!(
        to_value(NativeVideoCapabilities::whatsapp()).unwrap(),
        profile
    );
}
