use std::time::Duration;

use axum::{body::Bytes, http::StatusCode};
use futures_util::{pin_mut, Stream, StreamExt};
use serde::de::DeserializeOwned;

pub(crate) trait TestResponse {
    fn status(&self) -> StatusCode;
    async fn diagnostic_body(self) -> String;
}

impl TestResponse for reqwest::Response {
    fn status(&self) -> StatusCode {
        self.status()
    }

    async fn diagnostic_body(self) -> String {
        body_preview(self.bytes_stream()).await
    }
}

impl TestResponse for axum::response::Response {
    fn status(&self) -> StatusCode {
        self.status()
    }

    async fn diagnostic_body(self) -> String {
        body_preview(self.into_body().into_data_stream()).await
    }
}

impl TestResponse for tokio_tungstenite::tungstenite::http::Response<Option<Vec<u8>>> {
    fn status(&self) -> StatusCode {
        self.status()
    }

    async fn diagnostic_body(self) -> String {
        String::from_utf8_lossy(self.body().as_deref().unwrap_or_default()).into_owned()
    }
}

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

pub(crate) async fn assert_status(response: impl TestResponse, expected: StatusCode) {
    assert_status_at(response, expected, "").await;
}

pub(crate) async fn assert_status_at(
    response: impl TestResponse,
    expected: StatusCode,
    context: &str,
) {
    let status = response.status();
    assert_eq!(
        status,
        expected,
        "{context}\n{}",
        response.diagnostic_body().await
    );
}

pub(crate) async fn checked_json<T: DeserializeOwned>(
    response: reqwest::Response,
    expected: impl FnOnce(StatusCode) -> bool,
) -> T {
    let status = response.status();
    let body = response
        .bytes()
        .await
        .unwrap_or_else(|error| panic!("could not read body of {status}: {error}"));
    assert!(
        expected(status),
        "{status}: {}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice(&body)
        .unwrap_or_else(|error| panic!("{error} in {status}: {}", String::from_utf8_lossy(&body)))
}
