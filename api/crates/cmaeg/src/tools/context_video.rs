use cmaeg_tools::context as pure;
use serde::Serialize;
use utoipa::ToSchema;

/// Bounded structural video profile; full decoding and provider acceptance remain separate.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NativeVideoCapabilities {
    pub video_codec: String,
    pub video_profile: String,
    pub audio_codec: String,
    pub max_audio_tracks: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub max_frame_rate: u32,
    pub max_duration_ms: u32,
    /// Total samples across video and optional audio tracks.
    pub max_samples: usize,
    pub progressive_only: bool,
    pub max_slices_per_frame: u32,
    pub fast_start_required: bool,
}
impl NativeVideoCapabilities {
    pub(super) fn whatsapp() -> Self {
        Self::bounded_baseline()
    }
    pub(super) fn bounded_baseline() -> Self {
        use crate::media::outbound_profiles::video;
        pure::video_profile(pure::VideoLimits {
            max_width: video::MAX_WIDTH,
            max_height: video::MAX_HEIGHT,
            max_frame_rate: video::MAX_FRAME_RATE,
            max_duration_ms: video::MAX_DURATION_MS,
            max_samples: video::MAX_SAMPLES,
        })
        .into()
    }
}

impl From<pure::VideoProfile> for NativeVideoCapabilities {
    fn from(profile: pure::VideoProfile) -> Self {
        let pure::VideoProfile {
            video_codec,
            video_profile,
            audio_codec,
            max_audio_tracks,
            max_width,
            max_height,
            max_frame_rate,
            max_duration_ms,
            max_samples,
            progressive_only,
            max_slices_per_frame,
            fast_start_required,
        } = profile;
        Self {
            video_codec,
            video_profile,
            audio_codec,
            max_audio_tracks,
            max_width,
            max_height,
            max_frame_rate,
            max_duration_ms,
            max_samples,
            progressive_only,
            max_slices_per_frame,
            fast_start_required,
        }
    }
}
