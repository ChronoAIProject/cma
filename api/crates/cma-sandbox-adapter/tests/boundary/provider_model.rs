use cma_sandbox_adapter::provider_model::{ProviderError, ProviderSandbox, ProviderSandboxRequest};
use cma_sandbox_adapter::provider_model_policy::{provider_http_rejection, ProviderHttpRejection};
use serde_json::json;

#[test]
fn provider_running_uses_exact_ascii_word_and_optional_status() {
    let absent: ProviderSandbox = serde_json::from_value(json!({"id": "fixture"})).unwrap();
    assert!(!absent.is_running());

    for mask in 0..128 {
        let mut state = *b"running";
        for (index, byte) in state.iter_mut().enumerate() {
            if mask & (1 << index) != 0 {
                byte.make_ascii_uppercase();
            }
        }
        let value: ProviderSandbox = serde_json::from_value(json!({
            "id": "fixture",
            "status": {
                "state": String::from_utf8(state.to_vec()).unwrap(),
                "reason": "irrelevant",
                "providerExtension": {"allowed": true},
            }
        }))
        .unwrap();
        assert!(value.is_running());
    }

    for state in [
        "", " runnin", " running", "running ", "runnin", "runninğ", "stopped",
    ] {
        let value: ProviderSandbox = serde_json::from_value(json!({
            "id": "fixture",
            "status": {"state": state},
        }))
        .unwrap();
        assert!(!value.is_running(), "{state:?}");
    }
}

#[test]
fn provider_request_retains_the_volume_refusal_and_wire_shape() {
    let value = json!({
        "image": {"uri": "fixture"},
        "entrypoint": [],
        "env": {},
        "resourceLimits": {},
        "timeout": null,
        "metadata": {},
    });
    let mut request: ProviderSandboxRequest = serde_json::from_value(value.clone()).unwrap();
    request.funded_until = Some(17);
    assert_eq!(serde_json::to_value(&request).unwrap(), value);
    assert!(request.validate_volumes().is_ok());

    let mut with_volume = value;
    with_volume["volumes"] = json!([{
        "name": "home",
        "pvc": {"claimName": "home", "createIfNotExists": true, "deleteOnSandboxTermination": true},
        "mountPath": "/home/agent",
        "readOnly": false,
    }]);
    let request: ProviderSandboxRequest = serde_json::from_value(with_volume.clone()).unwrap();
    assert_eq!(serde_json::to_value(&request).unwrap(), with_volume);
    assert!(matches!(
        request.validate_volumes(),
        Err(ProviderError::Malformed(detail)) if detail == "volume claims must be allocated before runtime creation"
    ));
}

#[test]
fn provider_http_rejection_accepts_only_the_exact_exception_statuses() {
    assert!(matches!(
        provider_http_rejection(404),
        ProviderHttpRejection::Unavailable
    ));
    assert!(matches!(
        provider_http_rejection(429),
        ProviderHttpRejection::AtCapacity
    ));
    for status in [403, 405, 428, 430, 500, u16::MAX] {
        assert!(matches!(
            provider_http_rejection(status),
            ProviderHttpRejection::Rejected
        ));
    }
}
