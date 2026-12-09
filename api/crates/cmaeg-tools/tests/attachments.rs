use cmaeg_tools::attachments::*;

fn composer(page: u32, budget: usize) -> Composer<&'static str> {
    Composer::new(
        page,
        budget,
        Reasons {
            not_found: "not_found",
            images_truncated: "images_truncated",
        },
    )
}
fn image(handle: usize, encoded_bytes: usize, at_ms: Option<u64>) -> Image {
    Image {
        handle,
        encoded_bytes,
        at_ms,
    }
}
fn failed(reason: &'static str) -> Part<'static, &'static str> {
    Part::Failed(Failure {
        reason,
        label: reason,
    })
}

#[test]
fn all_twenty_five_routes_preserve_artifacts_and_hints() {
    use ArtifactKind as A;
    use ReadPlan as P;
    let families = [
        Family::Image,
        Family::Audio,
        Family::Video,
        Family::Text,
        Family::Other,
    ];
    let views = [
        ViewKind::Auto,
        ViewKind::Image,
        ViewKind::Text,
        ViewKind::Frames,
        ViewKind::Download,
    ];
    let expected = [
        [
            P::Derive(A::Image),
            P::Derive(A::Image),
            P::Unsupported(Some(ViewHint::Image)),
            P::Unsupported(Some(ViewHint::Image)),
            P::Link,
        ],
        [
            P::Derive(A::Transcript),
            P::Unsupported(None),
            P::Derive(A::Transcript),
            P::Unsupported(None),
            P::Link,
        ],
        [
            P::VideoAuto,
            P::Unsupported(Some(ViewHint::Frames)),
            P::Derive(A::Transcript),
            P::Derive(A::Visuals),
            P::Link,
        ],
        [
            P::Derive(A::Text),
            P::Unsupported(None),
            P::Derive(A::Text),
            P::Unsupported(None),
            P::Link,
        ],
        [
            P::MetadataOnly,
            P::Unsupported(None),
            P::Unsupported(None),
            P::Unsupported(None),
            P::Link,
        ],
    ];
    for (family, row) in families.into_iter().zip(expected) {
        for (view, expected) in views.into_iter().zip(row) {
            assert_eq!(plan(family, view), expected, "{family:?}/{view:?}");
        }
    }
}

#[test]
fn request_bounds_are_injected_and_inclusive() {
    for (max_index, max_page) in [(3, 7), (9, 64)] {
        assert!(valid_request(0, 1, max_index, max_page));
        assert!(valid_request(max_index, max_page, max_index, max_page));
        assert!(!valid_request(max_index + 1, 1, max_index, max_page));
        assert!(!valid_request(0, 0, max_index, max_page));
        assert!(!valid_request(0, max_page + 1, max_index, max_page));
    }
    assert!(!valid_request(0, 1, 0, 0));
}

#[test]
fn image_selection_is_a_prefix_with_an_inclusive_cap() {
    let mut c = composer(1, 10);
    for (id, bytes) in [(0, 4), (1, 6), (2, 1), (3, 0)] {
        assert!(c.take(Artifact::Image(image(id, bytes, None))));
    }
    let out = c.finish();
    assert_eq!(
        out.images
            .iter()
            .map(|image| image.handle)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(out
        .images
        .iter()
        .all(|image| image.origin == ImageOrigin::Normalized));
    assert_eq!(out.raw_image_bytes, 10);
    assert_eq!(out.status, Status::Ready);
    assert_eq!(out.reason, Some("images_truncated"));
    assert_eq!(
        out.notice.as_deref(),
        Some("2 image(s) omitted: one result carries at most 1 MiB of images")
    );
    let mut c = composer(1, 10);
    c.take(Artifact::Visuals(vec![
        image(0, 11, None),
        image(1, 1, None),
    ]));
    assert!(c.finish().images.is_empty());
}

#[test]
fn image_bytes_never_wrap_even_at_usize_max() {
    let mut c = composer(1, usize::MAX);
    c.take(Artifact::Image(image(0, usize::MAX, None)));
    c.take(Artifact::Image(image(1, 1, None)));
    let out = c.finish();
    assert_eq!(out.raw_image_bytes, usize::MAX);
    assert_eq!(out.images.len(), 1);
    let mut c = composer(1, 0);
    c.take(Artifact::Image(image(0, 0, None)));
    c.take(Artifact::Image(image(1, 1, None)));
    assert_eq!(c.finish().images.len(), 1);
}

#[test]
fn frames_are_stably_sorted_and_each_image_has_its_own_origin() {
    let mut c = composer(1, 100);
    c.take(Artifact::Visuals(vec![
        image(0, 1, Some(20)),
        image(1, 1, None),
        image(2, 1, Some(10)),
        image(3, 1, Some(10)),
        image(4, 1, None),
    ]));
    let out = c.finish();
    assert_eq!(
        out.images
            .iter()
            .map(|image| image.handle)
            .collect::<Vec<_>>(),
        [1, 4, 2, 3, 0]
    );
    assert_eq!(
        out.images
            .iter()
            .map(|image| image.origin)
            .collect::<Vec<_>>(),
        [
            ImageOrigin::PlatformThumbnail,
            ImageOrigin::PlatformThumbnail,
            ImageOrigin::Keyframe,
            ImageOrigin::Keyframe,
            ImageOrigin::Keyframe,
        ]
    );
    assert_eq!(out.raw_image_bytes, 5);
}

#[test]
fn pages_report_absence_without_losing_count_or_truncation() {
    let pages = vec!["one".into(), "two".into()];
    for (page, expected, present) in [
        (0, "", false),
        (1, "one", true),
        (2, "two", true),
        (3, "", false),
        (u32::MAX, "", false),
    ] {
        let mut c = composer(page, 10);
        assert_eq!(
            c.take(Artifact::Text(TextPages {
                pages: &pages,
                truncated: true
            })),
            present
        );
        let out = c.finish();
        let text = out.text.unwrap();
        assert_eq!(text.source, TextSource::Document);
        assert_eq!(
            (text.page, text.pages, text.content.as_str()),
            (page, 2, expected)
        );
        assert!(text.truncated);
        assert_eq!(out.status, Status::Ready);
        assert_eq!(out.reason, None);
    }
    let mut c = composer(1, 10);
    assert!(!c.take(Artifact::Text(TextPages {
        pages: &[],
        truncated: false
    })));
    assert_eq!(c.finish().text.unwrap().pages, 0);
}

#[test]
fn every_pair_of_video_outcomes_preserves_precedence_and_part_order() {
    fn part(n: usize, label: &'static str) -> Part<'static, &'static str> {
        match n {
            0 => Part::Ready(Artifact::Image(image(0, 1, None))),
            1 => Part::Pending(if label == "frames" { 100 } else { 50 }),
            2 => failed(label),
            _ => Part::Ready(Artifact::Text(TextPages {
                pages: &[],
                truncated: false,
            })),
        }
    }
    for frames in 0..4 {
        for transcript in 0..4 {
            let mut c = composer(1, 10);
            c.video(part(frames, "frames"), part(transcript, "transcript"));
            let out = c.finish();
            if frames == 0 || transcript == 0 {
                assert_eq!(out.status, Status::Ready);
                assert_eq!(out.retry_after_ms, None);
                assert_eq!(out.reason, None);
            } else if frames == 1 || transcript == 1 {
                assert_eq!(out.status, Status::Pending);
                assert_eq!(
                    out.retry_after_ms,
                    Some(if transcript == 1 { 50 } else { 100 })
                );
                assert_eq!(out.reason, None);
            } else {
                assert_eq!(out.status, Status::Unavailable);
                assert_eq!(
                    out.reason,
                    Some(if transcript == 3 {
                        "not_found"
                    } else {
                        "transcript"
                    })
                );
            }
            let notices: Vec<_> = [("frames", frames), ("transcript", transcript)]
                .into_iter()
                .filter_map(|(label, n)| match n {
                    0 => None,
                    1 => Some(format!("{label} pending")),
                    2 => Some(format!("{label} unavailable: {label}")),
                    _ => Some(format!("{label} unavailable: not_found")),
                })
                .collect();
            assert_eq!(
                out.notice,
                (!notices.is_empty()).then(|| notices.join("; "))
            );
        }
    }
}

#[test]
fn omission_follows_part_notices_and_transcript_notice_is_last() {
    let pages = vec!["words".into()];
    let mut c = composer(1, 1);
    c.push_notice("first".into());
    c.take(Artifact::Image(image(0, 2, None)));
    c.video(
        failed("decode_failed"),
        Part::Ready(Artifact::Transcript {
            document: TextPages {
                pages: &pages,
                truncated: false,
            },
            truncated_at_seconds: Some(3725),
        }),
    );
    let out = c.finish();
    assert_eq!(out.status, Status::Ready);
    assert_eq!(out.text.unwrap().source, TextSource::Transcript);
    assert_eq!(out.notice.as_deref(), Some("first; frames unavailable: decode_failed; 1 image(s) omitted: one result carries at most 1 MiB of images; transcript covers only the first 1:02:05 of the audio"));
}

#[test]
fn transcript_clock_and_repeated_transcripts_keep_original_semantics() {
    let pages = vec!["words".into()];
    for (seconds, clock) in [
        (59, "0:59"),
        (3599, "59:59"),
        (3600, "1:00:00"),
        (3725, "1:02:05"),
    ] {
        let mut c = composer(1, 10);
        c.take(Artifact::Transcript {
            document: TextPages {
                pages: &pages,
                truncated: false,
            },
            truncated_at_seconds: Some(seconds),
        });
        assert_eq!(
            c.finish().notice.unwrap(),
            format!("transcript covers only the first {clock} of the audio")
        );
    }
    let mut c = composer(1, 10);
    for truncated_at_seconds in [Some(59), None] {
        c.take(Artifact::Transcript {
            document: TextPages {
                pages: &pages,
                truncated: false,
            },
            truncated_at_seconds,
        });
    }
    assert!(c.finish().notice.is_none());
}

#[test]
fn state_transitions_preserve_unrelated_fields() {
    let pages = vec!["text".into()];
    let mut c = composer(1, 10);
    c.take(Artifact::Metadata("text/plain"));
    c.take(Artifact::Text(TextPages {
        pages: &pages,
        truncated: false,
    }));
    c.take(Artifact::Image(image(7, 2, None)));
    c.push_notice("existing".into());
    c.pending(90);
    c.unavailable("first_failure");
    c.pending(80);
    c.video(Part::Ready(Artifact::Excerpt), failed("second_failure"));
    let out = c.finish();
    assert_eq!(out.status, Status::Pending);
    assert_eq!(out.retry_after_ms, Some(80));
    assert_eq!(out.reason, Some("first_failure"));
    assert_eq!(out.detected_type.as_deref(), Some("text/plain"));
    assert_eq!(out.text.unwrap().content, "text");
    assert_eq!(out.images[0].handle, 7);
    assert_eq!(
        out.notice.as_deref(),
        Some("existing; transcript unavailable: second_failure")
    );
    let mut c = composer(1, 10);
    c.pending(42);
    c.unavailable("first");
    c.unavailable("last");
    let out = c.finish();
    assert_eq!(out.status, Status::Unavailable);
    assert_eq!(out.retry_after_ms, Some(42));
    assert_eq!(out.reason, Some("last"));
}
