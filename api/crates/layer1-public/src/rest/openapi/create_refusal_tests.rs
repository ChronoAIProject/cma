use super::*;
use serde_json::{json, Value};

#[test]
fn create_refusals_describe_both_envelopes_and_attempt_only_evidence() {
    let full = serde_json::to_value(crate::rest::openapi::document()).unwrap();
    let focused = crate::rest::openapi::agent_manager::document();
    for path in CREATE_PATHS {
        let response = &full["paths"][path]["post"]["responses"]["503"];
        if path == "/api/v1/agents" {
            assert_eq!(
                response,
                &focused["paths"][path]["post"]["responses"]["503"]
            );
        } else {
            assert!(focused["paths"][path]["post"].is_null());
        }
        for media in ["application/json", "application/problem+json"] {
            assert_eq!(
                response["content"][media]["schema"]["$ref"],
                "#/components/schemas/ProblemDocument"
            );
        }
        let description = response["description"].as_str().unwrap();
        for text in [
            "store_failed",
            "retryable=false",
            "identity_unavailable",
            "retryable=true",
            "Cache-Control: no-store",
        ] {
            assert!(description.contains(text));
        }
        let retry = &response["headers"]["Retry-After"];
        assert_eq!(retry["schema"]["type"], "integer");
        assert_eq!(retry["schema"]["minimum"], json!(1));
        assert!(retry["description"]
            .as_str()
            .unwrap()
            .contains("absent for store and local authority-fence failures"));
        let evidence = &response["headers"][HEADER];
        assert_eq!(evidence["schema"]["enum"], json!([NOT_ADMITTED]));
        let description = evidence["description"].as_str().unwrap();
        for text in [
            "disabled by default",
            "this HTTP attempt",
            "before its create handler ran",
            "Earlier attempts",
            "caller's own policy",
        ] {
            assert!(description.contains(text));
        }
        assert_eq!(evidence.get("required"), None::<&Value>);
    }
}
