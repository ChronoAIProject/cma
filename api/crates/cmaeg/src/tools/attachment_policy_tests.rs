use super::*;
use crate::tools::{AttachmentImageOrigin, AttachmentStatus, MediaAuthorization, MediaDownload};
use bytes::Bytes;
use serde_json::json;

fn attachment() -> Attachment {
    serde_json::from_value(json!({
        "reference":"fixture", "kind":"video", "filename":"clip.mp4",
        "mime_type":"video/mp4", "size_bytes":123, "duration_seconds":9, "width":320, "height":240,
    }))
    .unwrap()
}
fn image(bytes: Bytes, at_ms: Option<u64>) -> NormalizedImage {
    NormalizedImage {
        bytes,
        mime: "image/jpeg",
        width: 20,
        height: 10,
        at_ms,
    }
}

#[test]
fn selected_handles_preserve_shared_buffers_metadata_and_download() {
    let attachment = attachment();
    let first = Bytes::from_static(b"first");
    let second = Bytes::from_static(b"second");
    let thumbnail = Bytes::from_static(b"thumbnail");
    let download = MediaDownload {
        method: "GET".into(),
        url: "https://gateway.example/v1/media/content".into(),
        expires_at: 100,
        authorization: MediaAuthorization {
            scheme: "Bearer".into(),
            token: "synthetic-test-value".into(),
        },
        curl: "synthetic command".into(),
    };
    let mut built = Built::new(2, &attachment, 1);
    built.view.download = Some(download.clone());
    built.view.detected_type = Some("video/mp4".into());
    built.push_notice("existing notice".into());
    assert!(built.take(&Derived::Visuals(vec![
        image(first.clone(), Some(10)),
        image(thumbnail.clone(), None),
        image(second.clone(), Some(10)),
    ])));
    let read = built.finish();
    let view = read.view;
    assert_eq!(view.index, 2);
    assert_eq!(view.kind, attachment.kind);
    assert_eq!(view.variant, attachment.variant);
    assert_eq!(view.filename, attachment.filename);
    assert_eq!(view.mime_type, attachment.mime_type);
    assert_eq!(view.size_bytes, attachment.size_bytes);
    assert_eq!(view.duration_seconds, attachment.duration_seconds);
    assert_eq!(view.width, attachment.width);
    assert_eq!(view.height, attachment.height);
    assert_eq!(view.download, Some(download));
    assert_eq!(view.detected_type.as_deref(), Some("video/mp4"));
    assert_eq!(view.notice.as_deref(), Some("existing notice"));
    assert_eq!(view.status, AttachmentStatus::Ready);
    for (index, original) in [&thumbnail, &first, &second].into_iter().enumerate() {
        assert_eq!(read.images[index].bytes.as_ptr(), original.as_ptr());
        let metadata = &view.images[index];
        assert_eq!(
            (metadata.width, metadata.height, metadata.bytes),
            (20, 10, original.len() as u32)
        );
        assert_eq!(metadata.mime_type, "image/jpeg");
        assert_eq!(
            metadata.origin,
            if index == 0 {
                AttachmentImageOrigin::PlatformThumbnail
            } else {
                AttachmentImageOrigin::Keyframe
            }
        );
        assert_eq!(metadata.at_ms, if index == 0 { None } else { Some(10) });
    }
    assert_eq!(
        read.raw_image_bytes,
        first.len() + second.len() + thumbnail.len()
    );
}

#[test]
fn multiple_takes_get_distinct_handles_and_prefix_budget_is_applied_once() {
    let bytes = Bytes::from(vec![0; MAX_RESULT_IMAGE_BYTES / 2]);
    let derived = Derived::Image(image(bytes.clone(), None));
    let mut built = Built::new(0, &attachment(), 1);
    assert!(built.take(&derived));
    assert!(built.take(&derived));
    assert!(built.take(&Derived::Image(image(
        Bytes::from_static(b"overflow"),
        None
    ))));
    assert!(built.take(&Derived::Image(image(Bytes::new(), None))));
    let read = built.finish();
    assert_eq!(read.images.len(), 2);
    assert_eq!(read.raw_image_bytes, MAX_RESULT_IMAGE_BYTES);
    assert!(read
        .images
        .iter()
        .all(|image| image.bytes.as_ptr() == bytes.as_ptr()));
    assert_eq!(read.view.images.len(), 2);
    assert!(read
        .view
        .images
        .iter()
        .all(|image| image.origin == AttachmentImageOrigin::Normalized));
    assert_eq!(read.view.reason, Some(Reason::ImagesTruncated));
    assert_eq!(
        read.view.notice.as_deref(),
        Some("2 image(s) omitted: one result carries at most 1 MiB of images")
    );
}

#[test]
fn leaf_detected_type_overrides_sniffed_type_and_video_failures_use_gateway_labels() {
    let mut built = Built::new(0, &attachment(), 1);
    built.view.detected_type = Some("application/octet-stream".into());
    assert!(built.take(&Derived::Metadata {
        mime: "video/mp4",
        family: Family::Video
    }));
    built.video(
        Part::Failed(Reason::DecodeFailed),
        Part::Failed(Reason::TranscriberFailed),
    );
    let view = built.finish().view;
    assert_eq!(view.detected_type.as_deref(), Some("video/mp4"));
    assert_eq!(view.status, AttachmentStatus::Unavailable);
    assert_eq!(view.reason, Some(Reason::TranscriberFailed));
    assert_eq!(
        view.notice.as_deref(),
        Some("frames unavailable: decode_failed; transcript unavailable: transcriber_failed")
    );
}

#[test]
fn facade_routes_keep_existing_artifacts_and_hint_literals() {
    for view in [AttachmentViewKind::Auto, AttachmentViewKind::Image] {
        assert!(matches!(
            plan(Family::Image, view),
            Plan::Derive(Artifact::Image)
        ));
    }
    for view in [AttachmentViewKind::Text, AttachmentViewKind::Frames] {
        assert!(matches!(
            plan(Family::Image, view),
            Plan::Unsupported(Some("use view \"image\""))
        ));
    }
    assert!(matches!(
        plan(Family::Video, AttachmentViewKind::Image),
        Plan::Unsupported(Some("use view \"frames\""))
    ));
    assert!(matches!(
        plan(Family::Video, AttachmentViewKind::Auto),
        Plan::VideoAuto
    ));
    assert!(matches!(
        plan(Family::Video, AttachmentViewKind::Frames),
        Plan::Derive(Artifact::Visuals)
    ));
    assert!(matches!(
        plan(Family::Audio, AttachmentViewKind::Text),
        Plan::Derive(Artifact::Transcript)
    ));
    assert!(matches!(
        plan(Family::Text, AttachmentViewKind::Auto),
        Plan::Derive(Artifact::Text)
    ));
    assert!(matches!(
        plan(Family::Other, AttachmentViewKind::Auto),
        Plan::MetadataOnly
    ));
    assert!(matches!(
        plan(Family::Other, AttachmentViewKind::Frames),
        Plan::Unsupported(None)
    ));
    for family in [
        Family::Image,
        Family::Audio,
        Family::Video,
        Family::Text,
        Family::Other,
    ] {
        assert!(matches!(
            plan(family, AttachmentViewKind::Download),
            Plan::Link
        ));
    }
}
