use cma_sandbox_contract::{
    ingress_budget::failure::AdmissionRefusal,
    runtime_output_ack_error::{AckErrorDisposition, AdmittedAckError},
};
use vstd::prelude::*;

verus! {

pub fn check_ack_error_disposition() {
    use AckErrorDisposition as D;
    use AdmittedAckError as E;

    let closed = E::Closed.disposition();
    assert(closed == D::Unavailable("runtime acknowledgement link ended")); // checks ack_error_disposition_rule with runtime_output_ack_error_client::check_ack_error_disposition in runtime_output_ack_error::ack_failure_preserves_every_category_and_display_value
    let full = E::Full.disposition();
    assert(full == D::AtCapacity("runtime acknowledgement queue is full"));
    let identity = E::IdentityTooLarge.disposition();
    assert(identity == D::Rejected("runtime acknowledgement identity exceeds its bound"));
    let poisoned = E::Poisoned.disposition();
    assert(poisoned == D::Unavailable("runtime acknowledgement queue is poisoned"));
    let capacity = E::InvalidCapacity.disposition();
    assert(capacity == D::Rejected("acknowledgement capacity must be positive"));
    let ownership = E::OwnershipRequired.disposition();
    assert(ownership == D::Unsupported("runtime acknowledgement has no admitted queue"));
    let refusal = AdmissionRefusal::AtCapacity { phase: "ACK allocation" };
    let admission = E::Admission(refusal).disposition();
    assert(admission == D::Admission(refusal));
}

}
