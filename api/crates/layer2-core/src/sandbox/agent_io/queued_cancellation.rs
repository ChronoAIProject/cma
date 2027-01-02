//! Human/API cancellation before a response has any durable dispatch binding.
//! Cancellation receipts use the existing command record plus an additive sidecar.

mod model;
mod read_effects;
pub use read_effects::QueuedCancellationReadEffects;
pub(super) mod reservation;
mod error;
mod write_effects;

pub use model::{
    AdmittedQueuedCancellation, QueuedCancellationBinding, QueuedCancellationObservation,
    QueuedCancellationOutcome, QueuedCancellationStatusView, QueuedCancellationSubmission,
    QueuedCancellationTarget,
};
pub use reservation::{queued_cancellation_eligible, QueuedCancellationReservation};
pub use error::QueuedCancellationError;
pub use write_effects::QueuedCancellationWriteEffects;
