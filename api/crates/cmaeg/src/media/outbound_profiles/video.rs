//! Structural MP4/3GPP eligibility under the gateway's outbound size limit.
pub(crate) use cmaeg_media::media::video::{
    Format, MAX_DURATION_MS, MAX_FRAME_RATE, MAX_HEIGHT, MAX_SAMPLES, MAX_WIDTH,
};

pub(crate) fn inspect(bytes: &[u8]) -> Option<Format> {
    cmaeg_media::media::video::inspect(bytes, crate::media::outbound::MAX_OUTBOUND_BYTES)
}

pub(crate) fn silent_mp4(bytes: &[u8]) -> bool {
    cmaeg_media::media::video::silent_mp4(bytes, crate::media::outbound::MAX_OUTBOUND_BYTES)
}

#[cfg(test)]
#[path = "video_tests.rs"]
pub(crate) mod tests;
