use std::{fmt, time::Duration};

/// Largest decoded image, in pixels. Test-enforced: every supported format at
/// this size decodes within [`DECODE_PEAK_BUDGET`] and [`DECODE_WALL_BUDGET`].
/// It admits an 18-megapixel camera's 5184x3456 but not 20 or 24 megapixels,
/// which as a progressive CMYK JPEG exceed the peak budget.
pub const MAX_PIXELS: u64 = 18_000_000;
/// Longest accepted side, in pixels. Test-enforced with [`MAX_PIXELS`].
pub const MAX_SIDE: u32 = 12_000;
/// The decoder allocation limit. `image` treats it as a hint some decoders
/// ignore, which is why [`MAX_PIXELS`] is checked from the header first.
pub const MAX_ALLOC: u64 = 128 * 1024 * 1024;
/// Peak bytes allocated by one normalization. Test-enforced.
pub const DECODE_PEAK_BUDGET: usize = 256 * 1024 * 1024;
/// Wall time of one normalization. Test-enforced; a blocking decode cannot be
/// cancelled, so this bound is what limits how long a decode permit is held.
pub const DECODE_WALL_BUDGET: Duration = Duration::from_secs(3);

/// The size an output must fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageBudget {
    pub max_side: u32,
    pub max_bytes: usize,
}

/// What a read result shows: 1 MiB of raw image bytes is about 1.4 MiB once
/// serialized, well inside the agent runtime's 4 MiB output frames.
pub const FULL: ImageBudget = ImageBudget {
    max_side: 2048,
    max_bytes: 1_048_576,
};
/// A preview: six fit in the budget of one [`FULL`] image.
pub const PREVIEW: ImageBudget = ImageBudget {
    max_side: 768,
    max_bytes: 163_840,
};

/// Why an image could not be normalized. No decoder message is kept: it can
/// quote input bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
    /// Not PNG, JPEG, GIF or WebP, or a feature of one the decoder lacks.
    UnsupportedFormat,
    /// Over [`MAX_PIXELS`] or [`MAX_SIDE`], or over the decoder's limits.
    TooLargePixels,
    DecodeFailed,
    /// Still over budget at the smallest step.
    TooLarge,
    /// The decode permit was not free before the deadline.
    TimedOut,
}

impl ImageError {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UnsupportedFormat => "unsupported_format",
            Self::TooLargePixels => "too_large_pixels",
            Self::DecodeFailed => "decode_failed",
            Self::TooLarge => "too_large",
            Self::TimedOut => "timed_out",
        }
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::error::Error for ImageError {}
