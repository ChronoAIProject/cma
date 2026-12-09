#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Image,
    Audio,
    Video,
    Text,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    Auto,
    Image,
    Text,
    Frames,
    Download,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    Image,
    Text,
    Transcript,
    Visuals,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewHint {
    Image,
    Frames,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPlan {
    Link,
    Derive(ArtifactKind),
    VideoAuto,
    Unsupported(Option<ViewHint>),
    MetadataOnly,
}
pub struct Image {
    pub handle: usize,
    pub encoded_bytes: usize,
    pub at_ms: Option<u64>,
}
pub struct TextPages<'a> {
    pub pages: &'a [String],
    pub truncated: bool,
}
pub enum Artifact<'a> {
    Image(Image),
    Visuals(Vec<Image>),
    Text(TextPages<'a>),
    Transcript {
        document: TextPages<'a>,
        truncated_at_seconds: Option<u32>,
    },
    Metadata(&'a str),
    Excerpt,
}
pub struct Failure<R> {
    pub reason: R,
    pub label: &'static str,
}
pub enum Part<'a, R> {
    Ready(Artifact<'a>),
    Pending(u32),
    Failed(Failure<R>),
}
pub struct Reasons<R> {
    pub not_found: R,
    pub images_truncated: R,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ready,
    Pending,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSource {
    Document,
    Transcript,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOrigin {
    Normalized,
    Keyframe,
    PlatformThumbnail,
}
pub struct SelectedImage {
    pub handle: usize,
    pub origin: ImageOrigin,
}
pub struct Text {
    pub source: TextSource,
    pub content: String,
    pub page: u32,
    pub pages: u32,
    pub truncated: bool,
}
pub struct Composition<R> {
    pub status: Status,
    pub reason: Option<R>,
    pub retry_after_ms: Option<u32>,
    pub text: Option<Text>,
    pub images: Vec<SelectedImage>,
    pub raw_image_bytes: usize,
    pub detected_type: Option<String>,
    pub notice: Option<String>,
}
