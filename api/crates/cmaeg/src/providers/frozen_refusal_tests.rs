use super::*;

#[tokio::test]
async fn funding_restriction_requires_closed_unadmitted_proof() {
    let problem = |reason| {
        serde_json::json!({"error": {
            "type": "invalid_request_error", "code": "sandbox_funding_restricted",
            "message": "Synthetic funding restriction.", "param": null,
            "reason_code": reason, "retryable": false,
            "account_ref": "synthetic-account", "standing_revision": "42",
            "top_up_url": "https://identity.example/billing/top-up?return_to=https%3A%2F%2Fcma.example%2Fusage%3Fbilling_return%3D1"
        }})
    };
    let control = problem("buffer_exceeded").to_string();
    let policy = CheckoutPolicy::new("https://identity.example", "https://cma.example").unwrap();
    let json = "application/json";
    let mut cases = ["buffer_exceeded", "service_limit", "account_suspended"]
        .map(|reason| {
            (
                reason,
                problem(reason).to_string(),
                json,
                false,
                Some(&policy),
                true,
            )
        })
        .to_vec();
    cases.extend([
        ("receipt", control.clone(), json, true, Some(&policy), false),
        (
            "wrong media",
            control.clone(),
            "text/plain",
            false,
            Some(&policy),
            false,
        ),
        (
            "body limit",
            format!("{control}{}", " ".repeat(64 * 1024)),
            json,
            false,
            Some(&policy),
            false,
        ),
        (
            "no checkout policy",
            control.clone(),
            json,
            false,
            None,
            false,
        ),
        (
            "duplicate revision",
            control.replace(
                "\"standing_revision\":\"42\"",
                "\"standing_revision\":\"42\",\"standing_revision\":\"42\"",
            ),
            json,
            false,
            Some(&policy),
            false,
        ),
    ]);
    for (field, value) in [
        ("standing_revision", "042"),
        ("param", "input"),
        ("type", "server_error"),
        ("unknown", "extra member"),
    ] {
        let mut body = problem("buffer_exceeded");
        body["error"][field] = value.into();
        cases.push((field, body.to_string(), json, false, Some(&policy), false));
    }
    for (label, body, media, admitted, policy, valid) in cases {
        let response = || {
            let mut response = axum::http::Response::builder()
                .status(402)
                .header("content-type", media);
            if admitted {
                response = response.header("x-cma-response-id", "resp_synthetic");
            }
            response
                .body(reqwest::Body::from(body.clone()))
                .unwrap()
                .into()
        };
        let prepared = preparation_funding_refusal(response(), policy).await;
        let (submitted, _) = refusal(response(), policy).await;
        assert_eq!(
            matches!(prepared, ProviderError::Rejected { status: 402, code } if code == FUNDING_RESTRICTED),
            valid,
            "{label}"
        );
        assert_eq!(
            matches!(submitted, FrozenSubmission::Rejected(code) if code == FUNDING_RESTRICTED),
            valid,
            "{label}"
        );
    }
}
