pub(super) use cmaeg_delivery::render::text::{chunks, discord, escaped, literal, TextStyle};

/// These legacy relay formats preserve Markdown punctuation in the source.
pub fn literal_platform(platform: cmaeg_core::channel::Platform) -> bool {
    use cmaeg_core::channel::Platform;
    matches!(
        platform,
        Platform::Lark | Platform::Feishu | Platform::Discord
    )
}
