mod model;
pub use model::{
    Artifact, ArtifactKind, Composition, Failure, Family, Image, ImageOrigin, Part, ReadPlan,
    Reasons, SelectedImage, Status, Text, TextPages, TextSource, ViewHint, ViewKind,
};

pub fn valid_request(index: u8, page: u32, max_index: u8, max_page: u32) -> bool {
    index <= max_index && (1..=max_page).contains(&page)
}

pub fn plan(family: Family, view: ViewKind) -> ReadPlan {
    use ViewKind as View;
    match (family, view) {
        (_, View::Download) => ReadPlan::Link,
        (Family::Image, View::Auto | View::Image) => ReadPlan::Derive(ArtifactKind::Image),
        (Family::Image, View::Text | View::Frames) => ReadPlan::Unsupported(Some(ViewHint::Image)),
        (Family::Audio, View::Auto | View::Text) => ReadPlan::Derive(ArtifactKind::Transcript),
        (Family::Video, View::Auto) => ReadPlan::VideoAuto,
        (Family::Video, View::Text) => ReadPlan::Derive(ArtifactKind::Transcript),
        (Family::Video, View::Frames) => ReadPlan::Derive(ArtifactKind::Visuals),
        (Family::Video, View::Image) => ReadPlan::Unsupported(Some(ViewHint::Frames)),
        (Family::Text, View::Auto | View::Text) => ReadPlan::Derive(ArtifactKind::Text),
        (Family::Other, View::Auto) => ReadPlan::MetadataOnly,
        (Family::Audio, View::Image | View::Frames)
        | (Family::Text, View::Image | View::Frames)
        | (Family::Other, View::Image | View::Text | View::Frames) => ReadPlan::Unsupported(None),
    }
}

pub struct Composer<R: Copy> {
    page: u32,
    max_image_bytes: usize,
    reasons: Reasons<R>,
    composition: Composition<R>,
    images: Vec<(ImageOrigin, Image)>,
    notices: Vec<String>,
    transcript_notice: Option<String>,
}

impl<R: Copy> Composer<R> {
    pub fn new(page: u32, max_image_bytes: usize, reasons: Reasons<R>) -> Self {
        Self {
            page,
            max_image_bytes,
            reasons,
            composition: Composition {
                status: Status::Ready,
                reason: None,
                retry_after_ms: None,
                text: None,
                images: Vec::new(),
                raw_image_bytes: 0,
                detected_type: None,
                notice: None,
            },
            images: Vec::new(),
            notices: Vec::new(),
            transcript_notice: None,
        }
    }

    pub fn pending(&mut self, retry_after_ms: u32) {
        self.composition.status = Status::Pending;
        self.composition.retry_after_ms = Some(retry_after_ms);
    }

    pub fn unavailable(&mut self, reason: R) {
        self.composition.status = Status::Unavailable;
        self.composition.reason = Some(reason);
    }

    pub fn push_notice(&mut self, notice: String) {
        self.notices.push(notice);
    }

    pub fn take(&mut self, artifact: Artifact<'_>) -> bool {
        match artifact {
            Artifact::Image(image) => {
                self.images.push((ImageOrigin::Normalized, image));
                true
            }
            Artifact::Visuals(mut frames) => {
                frames.sort_by_key(|frame| frame.at_ms);
                for frame in frames {
                    let origin = if frame.at_ms.is_some() {
                        ImageOrigin::Keyframe
                    } else {
                        ImageOrigin::PlatformThumbnail
                    };
                    self.images.push((origin, frame));
                }
                true
            }
            Artifact::Text(document) => self.text(TextSource::Document, document),
            Artifact::Transcript {
                document,
                truncated_at_seconds,
            } => {
                self.transcript_notice = truncated_at_seconds.map(|seconds| {
                    format!(
                        "transcript covers only the first {} of the audio",
                        clock(seconds)
                    )
                });
                self.text(TextSource::Transcript, document)
            }
            Artifact::Metadata(mime) => {
                self.composition.detected_type = Some(mime.to_owned());
                true
            }
            Artifact::Excerpt => true,
        }
    }

    fn text(&mut self, source: TextSource, document: TextPages<'_>) -> bool {
        let pages = u32::try_from(document.pages.len()).unwrap_or(u32::MAX);
        let content = self
            .page
            .checked_sub(1)
            .and_then(|position| usize::try_from(position).ok())
            .and_then(|position| document.pages.get(position));
        self.composition.text = Some(Text {
            source,
            content: content.cloned().unwrap_or_default(),
            page: self.page,
            pages,
            truncated: document.truncated,
        });
        content.is_some()
    }

    pub fn video(&mut self, frames: Part<'_, R>, transcript: Part<'_, R>) {
        let mut retry = None;
        let mut ready = false;
        let mut failures = Vec::new();
        for (label, part) in [("frames", frames), ("transcript", transcript)] {
            match part {
                Part::Ready(artifact) => {
                    if self.take(artifact) {
                        ready = true;
                    } else {
                        self.notices.push(format!("{label} unavailable: not_found"));
                        failures.push(self.reasons.not_found);
                    }
                }
                Part::Pending(after) => {
                    self.notices.push(format!("{label} pending"));
                    retry = Some(retry.map_or(after, |current: u32| current.min(after)));
                }
                Part::Failed(failure) => {
                    self.notices
                        .push(format!("{label} unavailable: {}", failure.label));
                    failures.push(failure.reason);
                }
            }
        }
        if ready {
            return;
        }
        if let Some(after) = retry {
            self.pending(after);
        } else if let Some(reason) = failures.last() {
            self.unavailable(*reason);
        }
    }

    pub fn finish(mut self) -> Composition<R> {
        let offered = self.images.len();
        for (origin, image) in self.images {
            if image.encoded_bytes > self.max_image_bytes - self.composition.raw_image_bytes {
                break;
            }
            self.composition.raw_image_bytes += image.encoded_bytes;
            self.composition.images.push(SelectedImage {
                handle: image.handle,
                origin,
            });
        }
        let omitted = offered - self.composition.images.len();
        if omitted > 0 {
            self.composition.reason = Some(self.reasons.images_truncated);
            self.notices.push(format!(
                "{omitted} image(s) omitted: one result carries at most 1 MiB of images"
            ));
        }
        self.notices.extend(self.transcript_notice);
        if !self.notices.is_empty() {
            self.composition.notice = Some(self.notices.join("; "));
        }
        self.composition
    }
}

fn clock(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
