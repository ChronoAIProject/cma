use std::error::Error as _;

use cma_sandbox_contract::{
    ingress_budget::failure::AdmissionRefusal,
    runtime_output_ack_error::{AckErrorDisposition as D, AdmittedAckError as E},
};

#[test]
fn ack_failure_preserves_every_category_and_display_value() {
    let refusal = AdmissionRefusal::InvalidPlan {
        phase: "ACK allocation",
    };
    for (error, expected, message) in [
        (
            E::IdentityTooLarge,
            D::Rejected("runtime acknowledgement identity exceeds its bound"),
            "runtime acknowledgement identity exceeds its bound",
        ),
        (
            E::Poisoned,
            D::Unavailable("runtime acknowledgement queue is poisoned"),
            "runtime acknowledgement queue is poisoned",
        ),
        (
            E::Full,
            D::AtCapacity("runtime acknowledgement queue is full"),
            "runtime acknowledgement queue is full",
        ),
        (
            E::Closed,
            D::Unavailable("runtime acknowledgement link ended"),
            "runtime acknowledgement link ended",
        ),
        (
            E::InvalidCapacity,
            D::Rejected("acknowledgement capacity must be positive"),
            "acknowledgement capacity must be positive",
        ),
        (
            E::OwnershipRequired,
            D::Unsupported("runtime acknowledgement has no admitted queue"),
            "runtime acknowledgement has no admitted queue",
        ),
        (
            E::from(refusal),
            D::Admission(refusal),
            "ingress allocation plan exceeds its supported bounds during ACK allocation",
        ),
    ] {
        assert_eq!(error.disposition(), expected);
        assert_eq!(error.to_string(), message);
        assert!(error.source().is_none());
    }
}
