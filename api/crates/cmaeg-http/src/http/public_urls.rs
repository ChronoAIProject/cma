//! Canonical navigation into the configured console OAuth authority.
use axum::{
    extract::{Path, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Router,
};
use reqwest::Url;

pub fn router(public_api_url: &str, console_public_url: String) -> Router {
    let api = Url::parse(public_api_url).expect("validated public API base");
    let prefix = api.path().trim_end_matches('/');
    Router::new()
        .route(&format!("{prefix}/legacy-console"), get(index))
        .route(
            &format!("{prefix}/legacy-console/channels/{{record}}"),
            get(channel),
        )
        .with_state(console_public_url)
}

async fn index(State(origin): State<String>, uri: Uri) -> Redirect {
    let mut target = origin + "/console";
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }
    Redirect::temporary(&target)
}

fn channel_redirect_url(origin: &str, record: &str) -> Option<String> {
    if record.is_empty()
        || record.len() > 512
        || matches!(record, "." | "..")
        || record
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
    {
        return None;
    }
    let mut url = Url::parse(origin).ok()?;
    let mut path = url.path_segments_mut().ok()?;
    path.pop_if_empty().extend(["console", "channels", record]);
    drop(path);
    Some(url.into())
}

async fn channel(State(origin): State<String>, Path(record): Path<String>) -> Response {
    match channel_redirect_url(&origin, &record) {
        Some(target) => Redirect::temporary(&target).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        handler::Handler,
        http::{header, Request},
    };
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    #[test]
    fn index_redirect_preserves_raw_query() {
        let origin = "https://console.example";
        for suffix in ["?tag=a%2Bb&next=%23section&tag=%2f+z", "", "?"] {
            let request = Request::builder()
                .uri(format!("/event-gateway/legacy-console{suffix}"))
                .body(Body::empty())
                .unwrap();
            let future = pin!(index.call(request, origin.to_owned()));
            let Poll::Ready(response) = future.poll(&mut Context::from_waker(Waker::noop())) else {
                panic!("redirect handler unexpectedly yielded");
            };
            assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
            assert_eq!(
                response.headers()[header::LOCATION].to_str().unwrap(),
                format!("{origin}/console{suffix}")
            );
        }
    }

    #[test]
    fn channel_redirect_encodes_safe_records_and_rejects_traversal_and_control_chars() {
        assert_eq!(
            channel_redirect_url("https://console.example", "rec-123").as_deref(),
            Some("https://console.example/console/channels/rec-123")
        );
        assert_eq!(
            channel_redirect_url("https://console.example/", "rec?a=1#b").as_deref(),
            Some("https://console.example/console/channels/rec%3Fa=1%23b")
        );
        let too_long = "a".repeat(513);
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a\nb",
            "a\0b",
            too_long.as_str(),
        ] {
            assert_eq!(
                channel_redirect_url("https://console.example", bad),
                None,
                "must reject {bad:?}"
            );
        }
        assert_eq!(channel_redirect_url("not-a-url", "rec-123"), None);
    }
}
