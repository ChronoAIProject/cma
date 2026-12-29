use cma_runtime_wire::resource_execution_protocol::{lease_status, LeaseStatus};

verus! {

pub fn check_receiver_lease(
    version: bool, created: u64, deadline: u64, receiver: Option<(bool, u64)>,
) {
    let got = lease_status(version, created, deadline, receiver);
    let ghost within_span = created < deadline && (deadline as int) <= (created as int) + 3000;
    let ghost expected = match (version, within_span, receiver) {
        (false, _, _) => LeaseStatus::Unsupported,
        (true, false, _) => LeaseStatus::InvalidIdentity,
        (true, true, Some((false, _))) => LeaseStatus::AudienceMismatch,
        (true, true, Some((true, tick))) if !(created <= tick < deadline) => LeaseStatus::Expired,
        _ => LeaseStatus::Accepted,
    };
    assert(got == expected); // checks receiver_lease_rule with check_receiver_lease in receiver_lease::receiver_lease_keeps_bounds_and_refusal_order
}

}
