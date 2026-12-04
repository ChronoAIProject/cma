use cmaeg_telegram::{classify_webhook_response, validate_webhook, WebhookError};
use serde_json::json;

#[test]
fn registration_preserves_url_and_secret_policy() {
    for url in [
        "https://example.invalid/hook",
        "https://example.invalid/hook?q=1",
        "https://127.0.0.1:8443/hook",
    ] {
        assert_eq!(validate_webhook(url, "fixture_secret-9"), Ok(()));
    }
    for url in [
        "http://example.invalid/hook",
        "/relative",
        "https://",
        "https://user@example.invalid/hook",
        "https://user:pass@example.invalid/hook",
        "https://example.invalid/hook#fragment",
    ] {
        assert_eq!(validate_webhook(url, "fixture"), Err(WebhookError::NotSent));
    }
    for secret in ["", "a b", "a,b", "é", "a/b"] {
        assert_eq!(
            validate_webhook("https://example.invalid", secret),
            Err(WebhookError::NotSent)
        );
    }
    assert!(validate_webhook("https://example.invalid", &"a".repeat(256)).is_ok());
    assert_eq!(
        validate_webhook("https://example.invalid", &"a".repeat(257)),
        Err(WebhookError::NotSent)
    );
}

#[test]
fn terminal_results_require_matching_envelopes() {
    for status in [200, 201, 299] {
        assert_eq!(
            classify_webhook_response(status, &json!({"ok":true,"result":true})),
            Ok(())
        );
    }
    for status in [199, 300, 400, 500] {
        assert_eq!(
            classify_webhook_response(status, &json!({"ok":true,"result":true})),
            Err(WebhookError::Unknown)
        );
    }
    for value in [
        json!({}),
        json!({"ok":true}),
        json!({"ok":true,"result":"true"}),
        json!({"ok":false,"error_code":500}),
        json!({"ok":false,"error_code":"400"}),
    ] {
        assert_eq!(
            classify_webhook_response(200, &value),
            Err(WebhookError::Unknown)
        );
    }
    for status in [200, 400] {
        assert_eq!(
            classify_webhook_response(status, &json!({"ok":false,"error_code":400})),
            Err(WebhookError::Refused)
        );
    }
    assert_eq!(
        classify_webhook_response(403, &json!({"ok":false,"error_code":400})),
        Err(WebhookError::Unknown)
    );
}

#[test]
fn rate_limit_delay_is_required_and_clamped() {
    for status in [200, 429] {
        for (delay, expected) in [(0, 1), (1, 1), (3600, 3600), (3601, 3600), (u64::MAX, 3600)] {
            assert_eq!(
                classify_webhook_response(
                    status,
                    &json!({"ok":false,"error_code":429,"parameters":{"retry_after":delay}})
                ),
                Err(WebhookError::RateLimited(expected))
            );
        }
        for delay in [json!(null), json!(-1), json!(1.5), json!("1"), json!(true)] {
            assert_eq!(
                classify_webhook_response(
                    status,
                    &json!({"ok":false,"error_code":429,"parameters":{"retry_after":delay}})
                ),
                Err(WebhookError::Unknown)
            );
        }
    }
    assert_eq!(
        classify_webhook_response(429, &json!({"ok":false,"error_code":429})),
        Err(WebhookError::Unknown)
    );
    assert!(!WebhookError::Unknown.settled());
    for error in [
        WebhookError::NotSent,
        WebhookError::Refused,
        WebhookError::RateLimited(1),
    ] {
        assert!(error.settled());
    }
}
