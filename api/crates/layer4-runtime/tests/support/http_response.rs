use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;

pub async fn checked_json<T: DeserializeOwned>(
    response: Response,
    expected: impl FnOnce(StatusCode) -> bool,
) -> T {
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(expected(status), "{status}: {body}");
    serde_json::from_str(&body).unwrap_or_else(|error| panic!("{error} in {status}: {body}"))
}

pub async fn assert_status(response: Response, expected: StatusCode) {
    let status = response.status();
    assert_eq!(status, expected, "{}", response.text().await.unwrap());
}
