//! Admission proof and bounded diagnostics are independent results of one body read.
use super::{FrozenSubmission, ProviderError, Value};
use crate::telemetry::provider_failure::code_token;
use serde::Deserialize;

pub(in crate::providers) const FUNDING_RESTRICTED: &str = "sandbox_funding_restricted";
const FUNDING_UNAVAILABLE: &str = "sandbox_funding_unavailable";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FundingEnvelope {
    error: FundingProblem,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FundingProblem {
    #[serde(rename = "type")]
    kind: String,
    code: String,
    message: String,
    param: (),
    reason_code: String,
    retryable: bool,
    account_ref: Value,
    standing_revision: Value,
    top_up_url: Value,
}

fn json_response(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

fn valid_authority(problem: &FundingProblem) -> bool {
    problem.account_ref.as_str().is_some_and(valid_text)
        && problem.standing_revision.as_str().is_some_and(|value| {
            value
                .parse::<i64>()
                .is_ok_and(|revision| revision >= 0 && revision.to_string() == value)
        })
        && problem
            .top_up_url
            .as_str()
            .filter(|value| value.len() <= 4096)
            .and_then(|value| reqwest::Url::parse(value).ok())
            .is_some_and(|url| {
                url.scheme() == "https"
                    && url.has_host()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none()
            })
}

fn valid_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn funding_code(status: u16, body: &[u8]) -> Option<&'static str> {
    let FundingEnvelope { error } = serde_json::from_slice(body).ok()?;
    let () = error.param;
    if !valid_text(&error.message) {
        return None;
    }
    let authority = valid_authority(&error);
    match (status, error.code.as_str()) {
        (402, FUNDING_RESTRICTED)
            if error.kind == "invalid_request_error"
                && !error.retryable
                && authority
                && matches!(
                    error.reason_code.as_str(),
                    "buffer_exceeded" | "service_limit" | "account_suspended"
                ) =>
        {
            Some(FUNDING_RESTRICTED)
        }
        (503, FUNDING_UNAVAILABLE)
            if error.kind == "server_error"
                && error.retryable
                && error.reason_code == "funding_unavailable"
                && (authority
                    || (error.account_ref.is_null()
                        && error.standing_revision.is_null()
                        && error.top_up_url.is_null())) =>
        {
            Some(FUNDING_UNAVAILABLE)
        }
        _ => None,
    }
}

pub(in crate::providers) async fn preparation_funding_refusal(
    response: reqwest::Response,
) -> ProviderError {
    let headers = response.headers();
    if !headers.contains_key("x-cma-response-id") && json_response(headers) {
        let body = super::super::recovery::bounded_body(response, 64 * 1024).await;
        if body
            .as_deref()
            .is_ok_and(|body| funding_code(402, body) == Some(FUNDING_RESTRICTED))
        {
            return ProviderError::Rejected {
                status: 402,
                code: FUNDING_RESTRICTED.into(),
            };
        }
    }
    ProviderError::Unavailable("provider funding response lacks proof of refusal".into())
}

pub(super) async fn refusal(response: reqwest::Response) -> (FrozenSubmission, ProviderError) {
    let status = response.status().as_u16();
    let retry_after = super::super::client::retry_after(response.headers());
    let unadmitted = !response.headers().contains_key("x-cma-response-id");
    let json = json_response(response.headers());
    let body = super::super::recovery::bounded_body(response, 64 * 1024)
        .await
        .ok();
    let proved_funding = if unadmitted && json {
        body.as_deref()
            .and_then(|bytes| funding_code(status, bytes))
    } else {
        None
    };
    if let Some(code) = proved_funding {
        let verdict = if code == FUNDING_RESTRICTED {
            FrozenSubmission::Rejected(code.into())
        } else if retry_after == Some(std::time::Duration::from_secs(5)) {
            FrozenSubmission::NotAcceptedWithCode {
                code: code.into(),
                retry_after,
            }
        } else {
            FrozenSubmission::Unknown
        };
        return (
            verdict,
            ProviderError::Rejected {
                status,
                code: code.into(),
            },
        );
    }
    let value = body
        .as_deref()
        .and_then(|body| serde_json::from_slice::<Value>(body).ok());
    let code = value
        .as_ref()
        .and_then(|v| v.get("code").or_else(|| v.pointer("/error/code")))
        .and_then(Value::as_str)
        .map(code_token)
        .unwrap_or("unrecognized");
    let diagnostic = ProviderError::Rejected {
        status,
        code: code.into(),
    };
    let Some(value) = value else {
        return (FrozenSubmission::Unknown, diagnostic);
    };
    let verdict = match status {
        400 => bad_request(&value, unadmitted, json),
        429 if conversation_not_ready(&value, unadmitted, json) => {
            return (
                FrozenSubmission::NotAcceptedWithCode {
                    code: "conversation_not_ready".into(),
                    retry_after,
                },
                ProviderError::Busy { retry_after },
            )
        }
        403 | 409 | 410 | 422 | 503 => documented_cma_refusal(&value, status, unadmitted, json),
        _ => FrozenSubmission::Unknown,
    };
    if matches!(&verdict, FrozenSubmission::NotAcceptedWithCode { code, .. } if code == "verified_sender_context_unavailable")
    {
        return (
            verdict,
            ProviderError::Unavailable("verified sender context unavailable".into()),
        );
    }
    (verdict, diagnostic)
}

fn bad_request(value: &Value, unadmitted: bool, json: bool) -> FrozenSubmission {
    let code = value.get("code").or_else(|| value.pointer("/error/code"));
    if code.and_then(Value::as_str) == Some("invalid_json") {
        return FrozenSubmission::Rejected("invalid_json".into());
    }
    if unadmitted
        && json
        && value["error"] == "validation_error"
        && value["error_code"] == 1008
        && value["message"].is_string()
    {
        return FrozenSubmission::Rejected("provider_validation_refused".into());
    }
    FrozenSubmission::Unknown
}

fn documented_cma_refusal(
    value: &Value,
    status: u16,
    unadmitted: bool,
    json: bool,
) -> FrozenSubmission {
    if !unadmitted
        || !json
        || value.as_object().is_none_or(|object| object.len() != 1)
        || value["error"]["type"]
            != if status == 503 {
                "server_error"
            } else {
                "invalid_request_error"
            }
    {
        return FrozenSubmission::Unknown;
    }
    let problem = &value["error"];
    match (status, problem["code"].as_str()) {
        (403, Some("verified_sender_context_invalid"))
        | (422, Some("verified_sender_context_unsupported")) => {
            FrozenSubmission::Rejected(problem["code"].as_str().unwrap().into())
        }
        (503, Some("verified_sender_context_unavailable")) => {
            FrozenSubmission::NotAcceptedWithCode {
                code: "verified_sender_context_unavailable".into(),
                retry_after: None,
            }
        }
        (409, Some(code @ "partition_agent_unavailable"))
        | (410, Some(code @ "partition_agent_missing"))
            if problem["param"] == "conversation" && problem["message"].is_string() =>
        {
            FrozenSubmission::Rejected(code.into())
        }
        _ => FrozenSubmission::Unknown,
    }
}
fn conversation_not_ready(value: &Value, unadmitted: bool, json: bool) -> bool {
    unadmitted
        && json
        && value.as_object().is_some_and(|object| object.len() == 1)
        && value["error"]["type"] == "invalid_request_error"
        && value["error"]["code"] == "conversation_not_ready"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn response(header: &str, admitted: bool, json: bool) -> reqwest::Response {
        let mut response = axum::http::Response::builder()
            .status(429)
            .header("retry-after", header)
            .header(
                "content-type",
                if json {
                    "application/json"
                } else {
                    "text/plain"
                },
            );
        if admitted {
            response = response.header("x-cma-response-id", "resp_fixture");
        }
        response
            .body(reqwest::Body::from(
                r#"{"error":{"type":"invalid_request_error","code":"conversation_not_ready"}}"#,
            ))
            .unwrap()
            .into()
    }

    #[tokio::test]
    async fn retry_after_requires_non_admission_and_bounded_delta_seconds() {
        for (header, expected) in [
            ("30", Some(Duration::from_secs(30))),
            ("0", Some(Duration::ZERO)),
            ("18446744073709551615", Some(Duration::from_secs(u64::MAX))),
            ("18446744073709551616", None),
            ("-1", None),
            ("1.5", None),
            ("Wed, 21 Oct 2015 07:28:00 GMT", None),
        ] {
            let (verdict, diagnostic) = refusal(response(header, false, true)).await;
            assert!(matches!(verdict,
                FrozenSubmission::NotAcceptedWithCode { code, retry_after }
                if code == "conversation_not_ready" && retry_after == expected));
            assert!(
                matches!(diagnostic, ProviderError::Busy { retry_after } if retry_after == expected)
            );
        }
        for (admitted, json) in [(true, true), (false, false)] {
            let (verdict, _) = refusal(response("30", admitted, json)).await;
            assert!(matches!(verdict, FrozenSubmission::Unknown));
        }
    }
}
