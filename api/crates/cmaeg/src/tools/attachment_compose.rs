//! Assembling an attachment view from derivation outcomes: the requested
//! text page, images in order within the per-result byte cap, and one
//! notice composed from every part's outcome.
use super::{
    attachment_view::{
        AttachmentImage, AttachmentImageOrigin, AttachmentStatus, AttachmentText,
        AttachmentTextSource, AttachmentUnavailableReason as Reason, AttachmentView,
    },
    attachments::{AttachmentRead, MAX_RESULT_IMAGE_BYTES},
};
use crate::media::{
    derive::{DeriveError, Derived},
    image::NormalizedImage,
    jobs::JobOutcome,
    text::TextDocument,
};
use cmaeg_core::activity::Attachment;
use cmaeg_tools::attachments as pure;
use std::sync::Arc;

/// One derivation's outcome within the call's wait.
pub(super) enum Part {
    Ready(Arc<Derived>),
    Pending(u32),
    Failed(Reason),
}

impl From<JobOutcome<Derived, DeriveError>> for Part {
    fn from(outcome: JobOutcome<Derived, DeriveError>) -> Self {
        match outcome {
            JobOutcome::Ready(derived) => Self::Ready(derived),
            JobOutcome::Pending { retry_after_ms } => {
                Self::Pending(u32::try_from(retry_after_ms).unwrap_or(u32::MAX))
            }
            JobOutcome::Failed(error) => Self::Failed(error.into()),
        }
    }
}

/// A view under construction, with the images selected for it.
pub(super) struct Built {
    pub(super) view: AttachmentView,
    images: Vec<Option<NormalizedImage>>,
    composer: pure::Composer<Reason>,
}

impl Built {
    pub(super) fn new(index: u8, attachment: &Attachment, page: u32) -> Self {
        Self {
            view: AttachmentView {
                index,
                kind: attachment.kind,
                variant: attachment.variant,
                filename: attachment.filename.clone(),
                mime_type: attachment.mime_type.clone(),
                detected_type: None,
                size_bytes: attachment.size_bytes,
                duration_seconds: attachment.duration_seconds,
                width: attachment.width,
                height: attachment.height,
                status: AttachmentStatus::Ready,
                reason: None,
                retry_after_ms: None,
                text: None,
                images: Vec::new(),
                notice: None,
                download: None,
            },
            images: Vec::new(),
            composer: pure::Composer::new(
                page,
                MAX_RESULT_IMAGE_BYTES,
                pure::Reasons {
                    not_found: Reason::NotFound,
                    images_truncated: Reason::ImagesTruncated,
                },
            ),
        }
    }

    pub(super) fn pending(&mut self, retry_after_ms: u32) {
        self.composer.pending(retry_after_ms);
    }

    pub(super) fn unavailable(&mut self, reason: Reason) {
        self.composer.unavailable(reason);
    }

    pub(super) fn push_notice(&mut self, notice: String) {
        self.composer.push_notice(notice);
    }

    pub(super) fn take(&mut self, derived: &Derived) -> bool {
        let artifact = self.adapt_derived(derived);
        self.composer.take(artifact)
    }

    fn image(&mut self, image: &NormalizedImage) -> pure::Image {
        let handle = self.images.len();
        self.images.push(Some(copy(image)));
        pure::Image {
            handle,
            encoded_bytes: image.bytes.len(),
            at_ms: image.at_ms,
        }
    }

    fn adapt_derived<'a>(&mut self, derived: &'a Derived) -> pure::Artifact<'a> {
        match derived {
            Derived::Image(image) => pure::Artifact::Image(self.image(image)),
            Derived::Visuals(frames) => {
                pure::Artifact::Visuals(frames.iter().map(|image| self.image(image)).collect())
            }
            Derived::Text(document) => pure::Artifact::Text(pages(document)),
            Derived::Transcript {
                document,
                truncated_at_seconds,
                ..
            } => pure::Artifact::Transcript {
                document: pages(document),
                truncated_at_seconds: *truncated_at_seconds,
            },
            Derived::Metadata { mime, .. } => pure::Artifact::Metadata(mime),
            Derived::Excerpt { .. } => pure::Artifact::Excerpt,
        }
    }

    fn adapt_part<'a>(&mut self, part: &'a Part) -> pure::Part<'a, Reason> {
        match part {
            Part::Ready(derived) => pure::Part::Ready(self.adapt_derived(derived)),
            Part::Pending(after) => pure::Part::Pending(*after),
            Part::Failed(reason) => pure::Part::Failed(pure::Failure {
                reason: *reason,
                label: reason.as_str(),
            }),
        }
    }

    pub(super) fn video(&mut self, frames: Part, transcript: Part) {
        let frames = self.adapt_part(&frames);
        let transcript = self.adapt_part(&transcript);
        self.composer.video(frames, transcript);
    }

    pub(super) fn finish(mut self) -> AttachmentRead {
        let composition = self.composer.finish();
        self.view.status = match composition.status {
            pure::Status::Ready => AttachmentStatus::Ready,
            pure::Status::Pending => AttachmentStatus::Pending,
            pure::Status::Unavailable => AttachmentStatus::Unavailable,
        };
        self.view.reason = composition.reason;
        self.view.retry_after_ms = composition.retry_after_ms;
        self.view.text = composition.text.map(|text| AttachmentText {
            source: match text.source {
                pure::TextSource::Document => AttachmentTextSource::Document,
                pure::TextSource::Transcript => AttachmentTextSource::Transcript,
            },
            content: text.content,
            page: text.page,
            pages: text.pages,
            truncated: text.truncated,
        });
        if let Some(mime) = composition.detected_type {
            self.view.detected_type = Some(mime);
        }
        self.view.notice = composition.notice;
        let mut images = Vec::new();
        for selected in composition.images {
            let image = self.images[selected.handle]
                .take()
                .expect("selected image exists once");
            let origin = match selected.origin {
                pure::ImageOrigin::Normalized => AttachmentImageOrigin::Normalized,
                pure::ImageOrigin::Keyframe => AttachmentImageOrigin::Keyframe,
                pure::ImageOrigin::PlatformThumbnail => AttachmentImageOrigin::PlatformThumbnail,
            };
            self.view.images.push(AttachmentImage {
                origin,
                mime_type: image.mime.to_owned(),
                width: image.width,
                height: image.height,
                bytes: u32::try_from(image.bytes.len()).unwrap_or(u32::MAX),
                at_ms: image.at_ms,
            });
            images.push(image);
        }
        AttachmentRead {
            view: self.view,
            images,
            raw_image_bytes: composition.raw_image_bytes,
        }
    }
}

fn pages(document: &TextDocument) -> pure::TextPages<'_> {
    pure::TextPages {
        pages: &document.pages,
        truncated: document.truncated,
    }
}

/// The image's bytes are shared, not copied.
fn copy(image: &NormalizedImage) -> NormalizedImage {
    NormalizedImage {
        bytes: image.bytes.clone(),
        mime: image.mime,
        width: image.width,
        height: image.height,
        at_ms: image.at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(pages: &[&str], truncated_at_seconds: Option<u32>) -> Derived {
        Derived::Transcript {
            source_sha256: "0".repeat(64),
            document: TextDocument {
                pages: pages.iter().map(|page| (*page).to_owned()).collect(),
                truncated: false,
            },
            usage_seconds: None,
            truncated_at_seconds,
        }
    }

    fn voice() -> Attachment {
        serde_json::from_value(serde_json::json!({"reference":"r","kind":"audio"})).unwrap()
    }

    #[test]
    fn a_truncated_transcript_carries_the_notice_last() {
        let mut built = Built::new(0, &voice(), 1);
        built.push_notice("first".into());
        assert!(built.take(&transcript(&["words"], Some(600))));
        let read = built.finish();
        assert_eq!(read.view.status, AttachmentStatus::Ready);
        assert_eq!(
            read.view.notice.as_deref(),
            Some("first; transcript covers only the first 10:00 of the audio")
        );
        let mut built = Built::new(0, &voice(), 1);
        assert!(built.take(&transcript(&["words"], Some(3_725))));
        assert_eq!(
            built.finish().view.notice.as_deref(),
            Some("transcript covers only the first 1:02:05 of the audio")
        );
    }

    #[test]
    fn a_page_past_the_last_is_not_found_with_the_page_count() {
        let mut built = Built::new(0, &voice(), 3);
        assert!(!built.take(&transcript(&["one", "two"], None)));
        let view = built.finish().view;
        assert_eq!(view.status, AttachmentStatus::Ready);
        let text = view.text.unwrap();
        assert_eq!((text.page, text.pages, text.content.as_str()), (3, 2, ""));
        assert!(view.notice.is_none());
    }

    #[test]
    fn clock_shows_hours_only_from_one_hour() {
        for (seconds, clock) in [(59, "0:59"), (3_599, "59:59"), (3_600, "1:00:00")] {
            let mut built = Built::new(0, &voice(), 1);
            assert!(built.take(&transcript(&["words"], Some(seconds))));
            assert_eq!(
                built.finish().view.notice.unwrap(),
                format!("transcript covers only the first {clock} of the audio")
            );
        }
    }
}
