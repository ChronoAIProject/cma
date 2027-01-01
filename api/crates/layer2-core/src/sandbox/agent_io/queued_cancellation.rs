//! Human/API cancellation before a response has any durable dispatch binding.
//! Cancellation receipts use the existing command record plus an additive sidecar.

mod model;
pub(super) mod reservation;

pub use model::{
    AdmittedQueuedCancellation, QueuedCancellationBinding, QueuedCancellationObservation,
    QueuedCancellationOutcome, QueuedCancellationStatusView, QueuedCancellationSubmission,
    QueuedCancellationTarget,
};
#[doc(hidden)]
pub use reservation::validate_source as validate_queued_source;
pub use reservation::{queued_cancellation_eligible, QueuedCancellationReservation};
