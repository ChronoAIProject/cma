use cmaeg_core::message::NativeMediaKind;

pub fn special(kind: NativeMediaKind) -> bool {
    matches!(
        kind,
        NativeMediaKind::Voice | NativeMediaKind::Animation | NativeMediaKind::Sticker
    )
}
