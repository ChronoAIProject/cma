use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    routing::any,
    Router,
};
use serde_json::json;
use std::{collections::VecDeque, sync::Mutex as StdMutex};
use std::{sync::Arc, time::Duration};

use crate::producer_token::{oauth::ClientCredentialsProvider, ProducerScope};

type Calls = Arc<StdMutex<Vec<(String, HeaderMap, String)>>>;

pub struct Server {
    pub url: reqwest::Url,
    pub calls: Calls,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
struct StateData {
    calls: Calls,
    replies: StdMutex<VecDeque<(u16, String)>>,
}
async fn handler(
    State(state): State<Arc<StateData>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, String) {
    state.calls.lock().unwrap().push((
        uri.to_string(),
        headers,
        String::from_utf8(body.to_vec()).unwrap(),
    ));
    let (status, body) = state
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .expect("unexpected exchange");
    if status == 0 {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    (StatusCode::from_u16(status.max(200)).unwrap(), body)
}
impl Server {
    pub async fn new(replies: Vec<(u16, String)>) -> Self {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let state = Arc::new(StateData {
            calls: calls.clone(),
            replies: StdMutex::new(replies.into()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/api/v1/billing/sandboxes/",
            listener.local_addr().unwrap()
        )
        .parse()
        .unwrap();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().fallback(any(handler)).with_state(state),
            )
            .await
            .unwrap();
        });
        Self { url, calls, task }
    }

    pub(crate) fn provider(&self) -> Arc<ClientCredentialsProvider> {
        ClientCredentialsProvider::new(
            &self.url,
            "test client +&".into(),
            "test secret +&".into(),
            ProducerScope::Funding,
        )
        .unwrap()
    }
}
pub fn issued(value: &str, ttl: u64) -> (u16, String) {
    (
        200,
        json!({"access_token": value, "token_type": "Bearer", "expires_in": ttl}).to_string(),
    )
}
