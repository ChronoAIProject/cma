//! The CMA workflow paths a sign-in may return to.

// Public budget authority: layer1-public/tests/fixtures/browser-auth-limits.json.
// Independent SDKs replay the same boundary; the web imports the TS SDK constant.
pub(super) use crate::redirect_rules::MAX_LOGIN_URL_BYTES;
use crate::redirect_rules::{
    decoded_prefill_text_allowed, prefill_encoded_length_allowed, redirect_components_allowed,
    redirect_path_plan, redirect_query_allowed, redirect_text_is_safe, task_prefill_encoded_tail,
    RedirectPath, TASK_PREFILL_PREFIX,
};

// Also applies redirect_rules::task_prefill_encoded_tail and redirect_rules::prefill_encoded_length_allowed.
// formal: core — Select the exact prefill prefix, then decode, validate and serialize the original text. | redirect_rules::decoded_prefill_text_allowed
pub(super) fn task_prefill_return_target(raw: &str) -> Option<String> {
    let encoded = task_prefill_encoded_tail(raw.as_bytes())?;
    if !prefill_encoded_length_allowed(encoded.len()) {
        return None;
    }
    let text = decode_task_prefill(encoded)?;
    if !decoded_prefill_text_allowed(&text) {
        return None;
    }
    let canonical = url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    prefill_encoded_length_allowed(canonical.len())
        .then(|| format!("{TASK_PREFILL_PREFIX}{canonical}"))
}

// formal: core — Decode the form units and convert the resulting bytes with Rust's UTF-8 validator. | redirect_rules::decode_prefill_bytes
fn decode_task_prefill(encoded: &[u8]) -> Option<String> {
    String::from_utf8(crate::redirect_rules::decode_prefill_bytes(encoded)?).ok()
}

pub(in crate::auth) fn app_return_target(value: &str) -> Result<String, ()> {
    return_target(value, false)
}

pub(super) fn interactive_return_target(value: &str) -> Result<String, ()> {
    return_target(value, true)
}

// Also applies the proved text, path and component rules.
// formal: core — Validate the original target, then apply the decoded query and exact path rules. | redirect_rules::redirect_query_allowed
fn return_target(value: &str, allow_agent_share: bool) -> Result<String, ()> {
    let (path, query) = value
        .split_once('?')
        .map_or((value, None), |(path, query)| (path, Some(query)));
    if !redirect_text_is_safe(value) {
        return Err(());
    }
    if let Some(query) = query {
        // Every eligible path allows at most one query key. A second decoded pair is refused.
        let mut pairs = url::form_urlencoded::parse(query.as_bytes());
        let first = pairs.next().map(|(key, _)| key);
        if !redirect_query_allowed(path, first.as_deref(), pairs.next().is_some()) {
            return Err(());
        }
    }
    match redirect_path_plan(path) {
        RedirectPath::Root => return Ok(value.to_owned()),
        RedirectPath::Components => {}
        RedirectPath::Refuse => return Err(()),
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
