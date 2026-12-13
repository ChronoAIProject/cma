use std::{error::Error, io};
use tokio::time::Instant;

use super::{ProxyState, TargetBase};
#[path = "upstream_model.rs"]
mod model;

#[derive(Clone)]
pub(super) enum Client {
    Default(reqwest::Client),
    ManagedHttps(std::sync::Arc<model::Model>),
}

impl Client {
    #[cfg(test)]
    pub(super) fn test_h2() -> Self {
        Self::ManagedHttps(std::sync::Arc::new(model::test_h2_client()))
    }

    pub(super) fn new(target: &TargetBase, model: bool) -> Self {
        if cfg!(target_os = "linux") && target.is_https() {
            Self::ManagedHttps(std::sync::Arc::new(model::client()))
        } else {
            Self::Default(super::proxy_client(reqwest::Client::builder(), model))
        }
    }
}

pub(super) async fn execute(
    state: &ProxyState,
    request: reqwest::Request,
    request_bytes: usize,
    received_at: Instant,
) -> Option<reqwest::Response> {
    let started = Instant::now();
    let prepare_ms = (started - received_at).as_millis() as u64;
    let result = match &state.client {
        Client::Default(client) => client.execute(request).await.map_err(Into::into),
        Client::ManagedHttps(client) => {
            let retry_unprocessed = state.model_proxy || request.method().is_safe();
            model::execute(client, request, retry_unprocessed).await
        }
    };
    let upstream_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(response) => {
            tracing::debug!(
                model = state.model_proxy,
                request_bytes,
                prepare_ms,
                upstream_ms,
                wire = ?response.version(),
                "credential proxy upstream response headers received"
            );
            Some(response)
        }
        Err(error) => {
            // Error text and HTTP/2 GOAWAY debug data can contain private upstream input.
            let (socket, h2) = causes(error.as_ref());
            let req = error.downcast_ref::<reqwest::Error>();
            let http = error.downcast_ref::<hyper_util::client::legacy::Error>();
            let connect = req.is_some_and(reqwest::Error::is_connect)
                || http.is_some_and(hyper_util::client::legacy::Error::is_connect);
            let timeout = req.is_some_and(reqwest::Error::is_timeout)
                || error.is::<tokio::time::error::Elapsed>()
                || socket.is_some_and(|err| err.kind() == io::ErrorKind::TimedOut);
            tracing::warn!(
                model = state.model_proxy,
                request_bytes,
                prepare_ms,
                upstream_ms,
                connect,
                timeout,
                request = req.is_none_or(reqwest::Error::is_request),
                io_kind = ?socket.map(io::Error::kind),
                errno = socket.and_then(io::Error::raw_os_error),
                wire = h2.map(|_| "HTTP/2"),
                h2_reason = h2.and_then(h2::Error::reason).map(u32::from),
                h2_remote = h2.map(h2::Error::is_remote),
                h2_reset = h2.map(h2::Error::is_reset),
                h2_go_away = h2.map(h2::Error::is_go_away),
                "credential proxy upstream request failed"
            );
            None
        }
    }
}

fn causes<'a>(
    mut error: &'a (dyn Error + 'static),
) -> (Option<&'a io::Error>, Option<&'a h2::Error>) {
    let mut socket = None;
    loop {
        if let Some(h2) = error.downcast_ref::<h2::Error>() {
            return (h2.get_io().or(socket), Some(h2));
        }
        if let Some(io) = error.downcast_ref::<io::Error>() {
            socket = Some(io);
            if let Some(inner) = io.get_ref() {
                error = inner;
                continue;
            }
        }
        let Some(source) = error.source() else {
            return (socket, None);
        };
        error = source;
    }
}

#[test]
fn retains_nested_os_timeout_without_formatting_the_wrapper() {
    let outer = io::Error::other(io::Error::from_raw_os_error(libc::ETIMEDOUT));
    let (socket, h2) = causes(&outer);
    let socket = socket.unwrap();
    assert_eq!(socket.kind(), io::ErrorKind::TimedOut);
    assert_eq!(socket.raw_os_error(), Some(libc::ETIMEDOUT));
    assert!(h2.is_none());
}

#[tokio::test]
async fn recognizes_a_remote_reset_in_the_request_error_chain() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = h2::server::handshake(socket).await.unwrap();
        let (_, mut response) = peer.accept().await.unwrap().unwrap();
        response.send_reset(h2::Reason::CANCEL);
        let _ = peer.accept().await;
    });
    let client = super::proxy_client(reqwest::Client::builder().http2_prior_knowledge(), true);
    let error = client
        .post(format!("http://{addr}/private-path"))
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .unwrap_err();
    let (socket, h2) = causes(&error);
    assert!(socket.is_none());
    let reset = h2.unwrap();
    assert!(reset.is_remote() && reset.is_reset() && !reset.is_go_away());
    assert_eq!(reset.reason(), Some(h2::Reason::CANCEL));
    server.abort();
}
