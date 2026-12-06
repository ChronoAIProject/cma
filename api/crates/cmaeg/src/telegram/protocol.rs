//! Converts service media kinds without importing service types into the leaf crate.
use cmaeg_core::message::NativeMediaKind;
use cmaeg_telegram::MediaKind;

pub(super) fn media_kind(kind: NativeMediaKind) -> MediaKind {
    match kind {
        NativeMediaKind::Image => MediaKind::Photo,
        NativeMediaKind::File => MediaKind::Document,
        NativeMediaKind::Audio => MediaKind::Audio,
        NativeMediaKind::Video => MediaKind::Video,
        NativeMediaKind::Voice => MediaKind::Voice,
        NativeMediaKind::Animation => MediaKind::Animation,
        NativeMediaKind::Sticker => MediaKind::Sticker,
    }
}
