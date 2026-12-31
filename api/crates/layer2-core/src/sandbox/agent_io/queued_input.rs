//! Revisions of input before runtime dispatch, preserving immutable admission receipts.
mod model;
mod reservation;
mod service;
pub(super) use model::queued_input;
pub use model::*;
pub use reservation::QueuedInputReservation;
