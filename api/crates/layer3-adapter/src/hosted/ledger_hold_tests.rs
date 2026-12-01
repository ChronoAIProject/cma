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
fn former_ledger_capacity_refusals_are_ordinary_failures() {
    for (code, detail) in [
        (
            "mutation_ledger_capacity",
            "runtime mutation ledger capacity is exhausted",
        ),
        (
            "mutation_authority_corrupt",
            "runtime mutation authority contains too many records",
        ),
        (
            "mutation_authority_corrupt",
            "mutation authority contains too many records",
        ),
        (
            "mutation_journal_corrupt",
            "runtime mutation journal contains too many entries",
        ),
    ] {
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
