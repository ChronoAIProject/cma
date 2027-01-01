//! Explicit response controls retain ordinary v1 commands and immutable target
//! evidence separately. Control delivery never proves response cancellation.

mod model;
mod reservation;

pub use model::{
    AdmittedTargetedControl, TargetedControlBinding, TargetedControlInspection,
    TargetedControlStatusView, TargetedControlSubmission, TargetedResponse,
};
pub use reservation::{steerable, ControlRevisionPolicy, TargetedControlReservation};

#[cfg(test)]
mod tests;
