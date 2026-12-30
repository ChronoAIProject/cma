use std::time::Duration;

use axum::{body::Bytes, http::StatusCode};
use futures_util::{pin_mut, Stream, StreamExt};
use serde::de::DeserializeOwned;

async fn body_preview<E: std::fmt::Display>(body: impl Stream<Item = Result<Bytes, E>>) -> String {
    const LIMIT: usize = 4_096;
    pin_mut!(body);
    let mut bytes = Vec::new();
    let outcome = tokio::time::timeout(Duration::from_secs(1), async {
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            let remaining = LIMIT - bytes.len();
            bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            if chunk.len() > remaining {
                return Ok(true);
            }
        }
        Ok::<_, E>(false)
    })
    .await;
    let body = String::from_utf8_lossy(&bytes);
    match outcome {
        Ok(Ok(false)) => body.into_owned(),
        Ok(Ok(true)) => format!("{body} [response body truncated]"),
        Ok(Err(error)) => format!("{body} [response body read failed: {error}]"),
        Err(_) => format!("{body} [response body read timed out]"),
    }
}

pub(crate) async fn assert_status(response: reqwest::Response, expected: StatusCode) {
    let status = response.status();
    assert_eq!(
        status,
        expected,
        "{}",
        body_preview(response.bytes_stream()).await
    );
}

pub(crate) async fn checked_json<T: DeserializeOwned>(
    response: reqwest::Response,
    expected: StatusCode,
) -> T {
    let status = response.status();
    let body = response
        .bytes()
        .await
        .unwrap_or_else(|error| panic!("could not read body of {status}: {error}"));
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body)
        .unwrap_or_else(|error| panic!("{error} in {status}: {}", String::from_utf8_lossy(&body)))
}
