//! Admitted frame bytes for the future qualified native protocol worker.

use layer3_adapter::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope, ReservationBundle, SharedOwned,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _};
use zeroize::Zeroizing;

use super::SecretValue;

const MAX_FRAME_BYTES: usize = super::MAX_FRAME_BYTES as usize;
const READ_BYTES: usize = MAX_FRAME_BYTES + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NativeFrameError {
    Refused(AdmissionRefusal),
    Unavailable,
}

impl From<AdmissionRefusal> for NativeFrameError {
    // formal: no decision — Carry the original adapter refusal in its error variant.
    fn from(error: AdmissionRefusal) -> Self {
        Self::Refused(error)
    }
}

/// Owns frame bytes only. The caller must separately qualify the original
/// buffered stream, its backing and task. Domain membership is not stream identity.
pub(super) struct NativeFrameRead {
    bytes: Zeroizing<Vec<u8>>,
    storage: ReservationBundle,
}

/// Retains framing disposition when a read future is dropped. The caller must
/// qualify this inline state and its owned buffered transport separately.
pub(super) struct NativeFrameStream<R> {
    reader: R,
    usable: bool,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native protocol stream qualification pending")
)]
impl<R: AsyncBufRead + Unpin + Send + 'static> NativeFrameStream<R> {
    // formal: no decision — Construct a fresh usable stream around the original reader.
    pub(super) fn new(reader: R) -> Self {
        Self {
            reader,
            usable: true,
        }
    }

    // formal: no decision — Read the retained stream flag.
    pub(super) fn is_usable(&self) -> bool {
        self.usable
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native protocol worker qualification pending")
)]
impl NativeFrameRead {
    // formal: core — Refuse foreign domains before admitting the original frame backing. | rules::owned_payload
    pub(super) fn admit(
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Self, NativeFrameError> {
        crate::rules::owned_payload(source.shares_custody_domain(policy), source).ok_or(
            AdmissionRefusal::InvalidPlan {
                phase: "native frame byte ownership",
            },
        )?;
        let storage = policy.admit(IngressClass::Data, frame_plan()?)?;
        Ok(Self {
            bytes: Zeroizing::new(vec![0; READ_BYTES]),
            storage,
        })
    }

    /// Consume through the first newline, leaving later buffered frames intact.
    /// JSON parsing and its independently admitted Value storage happen later.
    // formal: blocked — Tokio AsyncBufRead is polled only after begin_native_frame_read accepts the stream and the admitted owner. finish_native_frame_read projects the terminal result. | failure_before_the_first_byte_leaves_the_stream_unusable
    pub(super) async fn read<R: AsyncBufRead + Unpin + Send + 'static>(
        self,
        stream: &mut NativeFrameStream<R>,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        let Some(admitted) = crate::rules::begin_native_frame_read(stream.is_usable(), self) else {
            return Err(NativeFrameError::Unavailable);
        };
        let outcome = admitted.read_owned(stream).await;
        crate::rules::finish_native_frame_read(&mut stream.usable, outcome)
    }

    // formal: blocked — Tokio AsyncBufRead supplies byte slices. native_frame_remaining, append_native_frame_prefix and validate_written_frame bind the reserved bytes to the consumption and UTF-8 effects. | newline_stops_before_the_next_buffered_frame
    async fn read_owned<R: AsyncBufRead + Unpin + Send + 'static>(
        mut self,
        stream: &mut NativeFrameStream<R>,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        use crate::rules::{NativeFrameAdvance, NativeFrameAfter};
        let mut used = 0;
        while crate::rules::native_frame_remaining(&self.bytes, used).is_some() {
            let available = stream
                .reader
                .fill_buf()
                .await
                .map_err(|_| NativeFrameError::Unavailable)?;
            let (count, after) = match crate::rules::append_native_frame_prefix(
                &mut self.bytes,
                &mut used,
                available,
            ) {
                NativeFrameAdvance::End => break,
                NativeFrameAdvance::Consume { count, after } => (count, after),
            };
            // Set before consumption so cancellation/unwind cannot erase the
            // fact that a prefix may be gone. Only a complete owned frame clears it.
            let count = crate::rules::begin_native_frame_consumption(&mut stream.usable, count);
            stream.reader.consume(count);
            match after {
                NativeFrameAfter::Poll => {}
                NativeFrameAfter::Complete => break,
            }
        }
        if !crate::rules::validate_written_frame(&self.bytes, used, MAX_FRAME_BYTES) {
            return Err(NativeFrameError::Unavailable);
        }
        // Preserve the admitted capacity. The unread suffix was zeroed before
        // the first read, so truncation cannot leave input outside the string.
        self.bytes.truncate(used);
        let bytes = std::mem::take(&mut *self.bytes);
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => {
                drop(Zeroizing::new(error.into_bytes()));
                return Err(NativeFrameError::Unavailable);
            }
        };
        Ok(self.storage.initialize(|| SecretValue::new(text)))
    }
}

// formal: core — Reserve the bounded frame plus its detection byte and shared owner. | rules::retained_read_bytes
fn frame_plan() -> Result<AllocationPlan, AdmissionRefusal> {
    crate::connections::ingress_plan(
        "native original frame bytes",
        crate::rules::retained_read_bytes(
            MAX_FRAME_BYTES,
            sizing::shared_owner_bytes::<SecretValue>(),
        ),
    )
}

#[cfg(test)]
#[path = "native_codex_ingress_protocol_tests.rs"]
mod tests;
