//! The CMA workflow paths a sign-in may return to.

// Public budget authority: layer1-public/tests/fixtures/browser-auth-limits.json.
// Independent SDKs replay the same boundary; the web imports the TS SDK constant.
pub(super) use crate::redirect_rules::MAX_LOGIN_URL_BYTES;
use crate::redirect_rules::{
    disallowed_task_prefill_char, prefill_encoded_length_allowed, prefill_text_length_allowed,
    redirect_components_allowed, redirect_path_is_safe, redirect_query_key_allowed,
    redirect_text_is_safe,
};

const TASK_PREFILL_PREFIX: &str = "/agent-manager?prefill=";

// formal: open — Apply decoded and encoded prefill rules around Unicode and form serialization. | task_prefill_canonicalization
pub(super) fn task_prefill_return_target(raw: &str) -> Option<String> {
    let encoded = raw.strip_prefix(TASK_PREFILL_PREFIX)?;
    if !prefill_encoded_length_allowed(encoded.len()) {
        return None;
    }
    let text = decode_task_prefill(encoded)?;
    if text.trim().is_empty()
        || !prefill_text_length_allowed(text.chars().count())
        || text.chars().any(disallowed_task_prefill_char)
    {
        return None;
    }
    let canonical = url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    prefill_encoded_length_allowed(canonical.len())
        .then(|| format!("{TASK_PREFILL_PREFIX}{canonical}"))
}

// formal: core — Decode the form units and convert the resulting bytes with Rust's UTF-8 validator. | redirect_rules::decode_prefill_bytes
fn decode_task_prefill(encoded: &str) -> Option<String> {
    String::from_utf8(crate::redirect_rules::decode_prefill_bytes(
        encoded.as_bytes(),
    )?)
    .ok()
}

pub(in crate::auth) fn app_return_target(value: &str) -> Result<String, ()> {
    return_target(value, false)
}

pub(super) fn interactive_return_target(value: &str) -> Result<String, ()> {
    return_target(value, true)
}

// formal: open — Apply the route and query constraints after form parsing and duplicate-key tracking. | browser_return_target
fn return_target(value: &str, allow_agent_share: bool) -> Result<String, ()> {
    let (path, query) = value
        .split_once('?')
        .map_or((value, None), |(path, query)| (path, Some(query)));
    if !redirect_text_is_safe(value) {
        return Err(());
    }
    if let Some(query) = query {
        let mut keys = std::collections::HashSet::new();
        for (key, _) in url::form_urlencoded::parse(query.as_bytes()) {
            if !keys.insert(key.clone()) || !redirect_query_key_allowed(path, key.as_ref()) {
                return Err(());
            }
        }
    }
    if path == "/" {
        return Ok(value.to_owned());
    }
    if !redirect_path_is_safe(path) {
        return Err(());
    }
    let segments = path
        .strip_prefix('/')
        .ok_or(())?
        .split('/')
        .collect::<Vec<_>>();
    if !redirect_components_allowed(&segments, allow_agent_share, query.is_some()) {
        return Err(());
    }
    Ok(value.to_owned())
}

pub(super) use crate::rules::opaque_path_segment;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn task_prefill_is_a_login_only_return_target() {
        use crate::auth::{flow::router, AuthMode, AuthState};
        use axum::{
            body::Body,
            http::{header, Request, StatusCode},
        };
        use tower::ServiceExt as _;

        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            target: String,
            canonical: Option<String>,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../layer1-public/tests/fixtures/browser-auth-task-prefill.json"
        ))
        .unwrap();
        let app = router(AuthState::in_memory(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Trusted {
                subject: "fixture-user".into(),
            },
            None,
        ));
        for case in cases {
            assert!(app_return_target(&case.target).is_err(), "{}", case.name);
            for prompt in ["", "&prompt=none"] {
                let uri = format!(
                    "/auth/login?return_to={}{prompt}",
                    super::super::urlencode(&case.target)
                );
                let response = app
                    .clone()
                    .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                if let Some(canonical) = &case.canonical {
                    assert_eq!(response.status(), StatusCode::SEE_OTHER, "{}", case.name);
                    assert_eq!(
                        response.headers()[header::LOCATION],
                        canonical.as_str(),
                        "{}",
                        case.name
                    );
                } else {
                    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{}", case.name);
                    assert!(
                        !response.headers().contains_key(header::LOCATION),
                        "{}",
                        case.name
                    );
                }
            }
        }
    }

    #[test]
    fn shared_browser_return_target_contract() {
        #[derive(serde::Deserialize)]
        struct Case {
            target: String,
            explicit: Option<String>,
            backend: bool,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../layer1-public/tests/fixtures/browser-auth-return-targets.json"
        ))
        .unwrap();
        for case in cases {
            assert_eq!(
                interactive_return_target(&case.target).is_ok(),
                case.backend,
                "raw target: {}",
                case.target
            );
            if let Some(emitted) = case.explicit {
                assert_eq!(
                    interactive_return_target(&emitted),
                    Ok(emitted.clone()),
                    "browser destination from {}",
                    case.target
                );
            }
        }
    }

    #[test]
    fn agent_share_requires_interactive_sign_in() {
        let share = "/agent-manager/share/shr_fixture";
        assert_eq!(interactive_return_target(share).as_deref(), Ok(share));
        assert!(app_return_target(share).is_err());
    }

    #[test]
    fn preserves_only_bounded_ui_query_state_without_changing_path_authority() {
        for target in [
            "/sandboxes/sbx_1?tab=access",
            "/bots/new?setup=%7B%22name%22%3A%22draft%22%7D",
        ] {
            assert_eq!(app_return_target(target).unwrap(), target);
        }
        for target in [
            "/sandboxes/sbx_1?tab=access&tab=activity",
            "/bots/new?setup=a&next=%2F%2Fevil.test",
            "/bots/new?token=authority",
            "/bots/new#token=authority",
            "/bots/new\r\nLocation: https://evil.test",
            "/sandboxes/../?tab=access",
            "//evil.test?tab=access",
            "/%2Fexample?tab=access",
        ] {
            assert!(app_return_target(target).is_err(), "{target}");
        }
        assert!(app_return_target(&format!("/bots/new?setup={}", "a".repeat(25065))).is_err());
    }
}
