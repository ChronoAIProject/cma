use super::{provider_http::runtime_failure, reply::failure_error};
use crate::wire::WireFailure;
use crate::AdapterError;

fn fixture(code: &str, detail: &str, retryable: bool) -> WireFailure {
    serde_json::from_value(serde_json::json!({
        "operation": "runtime_status",
        "code": code,
        "detail": detail,
        "retryable": retryable,
    }))
    .unwrap()
}

#[test]
fn former_ledger_capacity_refusal_is_an_ordinary_failure() {
    let code = "mutation_ledger_capacity";
    let detail = "runtime mutation ledger capacity is exhausted";
    for map in [failure_error, runtime_failure] {
        let error = map(fixture(code, detail, false)).context("cleanup");
        assert!(
            matches!(error, AdapterError::Rejected(ref detail) if detail.starts_with("cleanup: "))
        );
        assert!(!error.is_runtime_loss());
        assert!(!matches!(error, AdapterError::AtCapacity(_)));
        assert!(matches!(
            map(fixture(code, detail, true)),
            AdapterError::Unavailable(_)
        ));
    }
}

#[test]
fn true_transport_capacity_keeps_its_own_failure_class() {
    for map in [failure_error, runtime_failure] {
        assert!(matches!(
            map(fixture(
                "at_capacity",
                "native HTTP request capacity is exhausted",
                false
            )),
            AdapterError::AtCapacity(_)
        ));
        assert!(matches!(
            map(fixture(
                "mutation_authority_conflict",
                "mutation authority contains too many records",
                false
            )),
            AdapterError::Rejected(_)
        ));
    }
}
