//! The CMA workflow paths a sign-in may return to.

// Public budget authority: layer1-public/tests/fixtures/browser-auth-limits.json.
// Independent SDKs replay the same boundary; the web imports the TS SDK constant.
pub(super) const MAX_LOGIN_URL_BYTES: usize = 4096;

const TASK_PREFILL_PREFIX: &str = "/agent-manager?prefill=";
const MAX_ENCODED_PREFILL_BYTES: usize = 2048;
const MAX_PREFILL_SCALARS: usize = 512;

pub(super) fn task_prefill_return_target(raw: &str) -> Option<String> {
    let encoded = raw.strip_prefix(TASK_PREFILL_PREFIX)?;
    if encoded.len() > MAX_ENCODED_PREFILL_BYTES {
        return None;
    }
    let text = decode_task_prefill(encoded)?;
    if text.trim().is_empty()
        || text.chars().count() > MAX_PREFILL_SCALARS
        || text.chars().any(disallowed_task_prefill_char)
    {
        return None;
    }
    let canonical = url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    (canonical.len() <= MAX_ENCODED_PREFILL_BYTES)
        .then(|| format!("{TASK_PREFILL_PREFIX}{canonical}"))
}

fn decode_task_prefill(encoded: &str) -> Option<String> {
    let mut remaining = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(remaining.len());
    while let Some((&byte, rest)) = remaining.split_first() {
        remaining = rest;
        match byte {
            b'+' => decoded.push(b' '),
            b'%' => {
                let [high, low, after_escape @ ..] = rest else {
                    return None;
                };
                let high = char::from(*high).to_digit(16)?;
                let low = char::from(*low).to_digit(16)?;
                decoded.push((high * 16 + low) as u8);
                remaining = after_escape;
            }
            b'.' | b'_' | b'*' | b'-' => decoded.push(byte),
            byte if byte.is_ascii_alphanumeric() => decoded.push(byte),
            _ => return None,
        }
    }
    String::from_utf8(decoded).ok()
}

fn disallowed_task_prefill_char(character: char) -> bool {
    character.is_control()
        || matches!(character, '\\' | '\u{2028}' | '\u{2029}')
        // Unicode General_Category=Format, matching Web's \p{Cf}.
        || matches!(
            character,
            '\u{00AD}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0001}'
                | '\u{E0020}'..='\u{E007F}'
        )
}

pub(in crate::auth) fn app_return_target(value: &str) -> Result<String, ()> {
    return_target(value, false)
}

pub(super) fn interactive_return_target(value: &str) -> Result<String, ()> {
    return_target(value, true)
}

fn return_target(value: &str, allow_agent_share: bool) -> Result<String, ()> {
    let (path, query) = value
        .split_once('?')
        .map_or((value, None), |(path, query)| (path, Some(query)));
    if value.len() > MAX_LOGIN_URL_BYTES
        || !value.is_ascii()
        || value.contains(['#', '\\'])
        || value.bytes().any(|b| b.is_ascii_control() || b == b' ')
    {
        return Err(());
    }
    if let Some(query) = query {
        let mut keys = std::collections::HashSet::new();
        for (key, _) in url::form_urlencoded::parse(query.as_bytes()) {
            if !keys.insert(key.clone())
                || !((path == "/bots/new" && key == "setup")
                    || (path.starts_with("/sandboxes/") && key == "tab"))
            {
                return Err(());
            }
        }
    }
    if path == "/" {
        return Ok(value.to_owned());
    }
    if path.len() > 256 || path.contains('%') {
        return Err(());
    }
    let segments = path
        .strip_prefix('/')
        .ok_or(())?
        .split('/')
        .collect::<Vec<_>>();
    if segments.iter().any(|segment| !opaque_path_segment(segment)) {
        return Err(());
    }
    match segments.as_slice() {
        ["agent-manager" | "event-gateway" | "image-manager" | "docs" | "usage"] => {}
        ["agent-manager", "share", _] if allow_agent_share && query.is_none() => {}
        ["docs", "event-gateway"] => {}
        ["t", public_id] if opaque_path_segment(public_id) => {}
        ["t", public_id, placement_id]
            if opaque_path_segment(public_id) && opaque_path_segment(placement_id) => {}
        ["triggers", "manage"] => {}
        ["triggers", "manage", trigger_id] if opaque_path_segment(trigger_id) => {}
        ["triggers", "manage", trigger_id, "embed"] if opaque_path_segment(trigger_id) => {}
        ["agents", agent_id] if opaque_path_segment(agent_id) => {}
        ["sandboxes", sandbox_id] if opaque_path_segment(sandbox_id) => {}
        ["bots"] => {}
        ["bots", bot_id] if opaque_path_segment(bot_id) => {}
        ["auth", "bot-father", "link", intent, "complete"] if opaque_path_segment(intent) => {}
        ["profiles"] | ["marketplace"] => {}
        ["profiles" | "marketplace", kind, profile_id]
            if matches!(*kind, "agent" | "workspace" | "sandbox")
                && opaque_path_segment(profile_id) => {}
        _ => return Err(()),
    }
    Ok(value.to_owned())
}

pub(super) fn opaque_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~'))
}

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
