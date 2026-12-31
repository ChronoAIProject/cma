use cma_auth::rules::creation_refusal_headers;

#[test]
fn creation_refusal_headers_require_enabled_matching_post() {
    let routes = ["/create-one", "/create-two"];
    for path in routes {
        let headers = creation_refusal_headers(true, "POST", path, &routes, "x-test", "record")
            .expect("configured POST");
        assert_eq!(
            (headers.evidence_name, headers.evidence_value),
            ("x-test", "record")
        );
        assert_eq!(headers.cache_control, "no-store");
    }
    for (enabled, method, path) in [
        (false, "POST", "/create-one"),
        (true, "GET", "/create-one"),
        (true, "POST", "/create-one/"),
    ] {
        assert!(
            creation_refusal_headers(enabled, method, path, &routes, "x-test", "record").is_none()
        );
    }
}
