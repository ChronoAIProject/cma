//! Admitted frame bytes for the future qualified native protocol worker.

use cma_sandbox_adapter::ingress_budget::{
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
    pub(super) fn new(reader: R) -> Self {
        Self {
            reader,
            usable: true,
        }
    }

    pub(super) fn is_usable(&self) -> bool {
        self.usable
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "native protocol worker qualification pending")
)]
impl NativeFrameRead {
    pub(super) fn admit(
        source: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Self, NativeFrameError> {
        if !source.shares_custody_domain(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "native frame byte ownership",
            }
            .into());
        }
        let storage = policy.admit(IngressClass::Data, frame_plan()?)?;
        Ok(Self {
            bytes: Zeroizing::new(vec![0; READ_BYTES]),
            storage,
        })
    }

    /// Consume through the first newline, leaving later buffered frames intact.
    /// JSON parsing and its independently admitted Value storage happen later.
    // formal: blocked — Tokio AsyncBufRead supplies bytes and consumption. The result of UTF-8 conversion and owned frame construction selects the proved terminal stream state. | partial_io_failure_preserves_the_existing_error_class
    pub(super) async fn read<R: AsyncBufRead + Unpin + Send + 'static>(
        self,
        stream: &mut NativeFrameStream<R>,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        if !stream.is_usable() {
            return Err(NativeFrameError::Unavailable);
        }
        let outcome = self.read_owned(stream).await;
        crate::rules::finish_native_frame_read(&mut stream.usable, outcome)
    }

    // formal: blocked — Tokio AsyncBufRead, String::from_utf8 and ReservationBundle::initialize supply the effects. The checked prefix and consumption step bind the bytes consumed before the next poll. | newline_stops_before_the_next_buffered_frame
    async fn read_owned<R: AsyncBufRead + Unpin + Send + 'static>(
        mut self,
        stream: &mut NativeFrameStream<R>,
    ) -> Result<SharedOwned<SecretValue>, NativeFrameError> {
        let mut used = 0;
        while used < READ_BYTES {
            let available = stream
                .reader
                .fill_buf()
                .await
                .map_err(|_| NativeFrameError::Unavailable)?;
            let (count, complete) = crate::rules::native_frame_chunk(available, READ_BYTES - used);
            if count == 0 {
                break;
            }
            self.bytes[used..used + count].copy_from_slice(&available[..count]);
            // Set before consumption so cancellation/unwind cannot erase the
            // fact that a prefix may be gone. Only a complete owned frame clears it.
            let count = crate::rules::begin_native_frame_consumption(&mut stream.usable, count);
            stream.reader.consume(count);
            used += count;
            if complete {
                break;
            }
        }
        let tail = used.checked_sub(1).map(|index| self.bytes[index]);
        if !crate::rules::valid_native_frame(used as u64, MAX_FRAME_BYTES as u64, tail) {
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
