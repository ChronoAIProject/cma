//! The speech-to-text seam.
//!
//! Callers depend on [`Transcriber`] only. [`DisabledTranscriber`] is the
//! baseline: with no speech-to-text configured, a transcript is refused as
//! `transcriber_disabled` before anything is fetched;
//! [`openai::OpenAiCompatibleTranscriber`] is selected once an endpoint is
//! configured. [`meter`] decides what a transcription costs and whether a
//! channel may still spend, and [`upload`] turns a fetched original into the
//! upload a transcriber receives.
pub mod meter;
pub mod openai;
pub mod upload;

use bytes::Bytes;
use futures_util::future::BoxFuture;
use std::fmt;
use tokio::time::Instant;

pub use cmaeg_media::media::audio::AudioContainer;

/// Audio bytes in a sniffed container.
pub struct AudioInput {
    pub bytes: Bytes,
    pub container: AudioContainer,
}

/// Content must never reach a log line, so only the size is shown.
impl fmt::Debug for AudioInput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioInput")
            .field("bytes", &self.bytes.len())
            .field("container", &self.container)
            .finish()
    }
}

/// A transcription, before normalization and paging.
pub struct Transcript {
    pub text: String,
    /// The audio duration the provider billed, when it reports one.
    pub usage_seconds: Option<u32>,
}

/// Content must never reach a log line, so only the size is shown.
impl fmt::Debug for Transcript {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Transcript")
            .field("bytes", &self.text.len())
            .field("usage_seconds", &self.usage_seconds)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscribeError {
    /// No transcriber is configured.
    Disabled,
    /// The transcriber does not accept this container.
    Unsupported,
    TimedOut,
    RateLimited,
    Failed,
}

/// Speech to text.
pub trait Transcriber: Send + Sync {
    /// Whether transcripts can be produced at all; callers refuse without
    /// fetching when they cannot.
    fn enabled(&self) -> bool;
    fn accepts(&self, container: AudioContainer) -> bool;
    fn transcribe<'a>(
        &'a self,
        input: AudioInput,
        deadline: Instant,
    ) -> BoxFuture<'a, Result<Transcript, TranscribeError>>;
}

/// The transcriber when none is configured.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledTranscriber;

impl Transcriber for DisabledTranscriber {
    fn enabled(&self) -> bool {
        false
    }

    fn accepts(&self, _container: AudioContainer) -> bool {
        false
    }

    fn transcribe<'a>(
        &'a self,
        _input: AudioInput,
        _deadline: Instant,
    ) -> BoxFuture<'a, Result<Transcript, TranscribeError>> {
        Box::pin(async { Err(TranscribeError::Disabled) })
    }
}
