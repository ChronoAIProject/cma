use cma_runtime_wire::runtime_failure::WireValueError;
use cma_sandbox_adapter::{assignment::AssignmentError, retirement::RetirementError};
use cma_sandbox_contract::error::AdapterError;

fn throttle() -> kube::Error {
    kube::Error::Api(Box::new(
        serde_json::from_value(serde_json::json!({
            "status": "Failure",
            "reason": "TooManyRequests",
            "code": 429,
            "message": "synthetic provider refusal"
        }))
        .unwrap(),
    ))
}

#[test]
fn assignment_retains_the_original_wire_provider_and_local_refusals() {
    for (input, expected) in [
        (
            AssignmentError::Rejected("local".into()),
            AdapterError::Rejected("local".into()),
        ),
        (
            AssignmentError::Unavailable("unavailable"),
            AdapterError::Unavailable("unavailable".into()),
        ),
        (
            AssignmentError::Wire(WireValueError::Rejected("wire".into())),
            AdapterError::Rejected("wire".into()),
        ),
        (
            AssignmentError::Wire(WireValueError::Unavailable("wire".into())),
            AdapterError::Unavailable("wire".into()),
        ),
        (
            AssignmentError::Provider(throttle()),
            AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
        ),
    ] {
        assert_eq!(AdapterError::from(input), expected);
    }
}

#[test]
fn retirement_retains_the_original_provider_and_local_refusals() {
    for (input, expected) in [
        (
            RetirementError::Rejected("local"),
            AdapterError::Rejected("local".into()),
        ),
        (
            RetirementError::Unavailable("unavailable"),
            AdapterError::Unavailable("unavailable".into()),
        ),
        (
            RetirementError::Provider(throttle()),
            AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
        ),
    ] {
        assert_eq!(AdapterError::from(input), expected);
    }
}
