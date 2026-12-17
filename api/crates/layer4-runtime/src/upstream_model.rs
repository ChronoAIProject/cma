use std::{io, time::Duration};

use axum::http::Uri;
use futures_util::StreamExt as _;
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::Client,
    rt::{TokioExecutor, TokioIo, TokioTimer},
};
use tokio::{
    net::{lookup_host, TcpSocket, TcpStream},
    time::{timeout_at, Instant},
};
use tower::util::BoxCloneSyncService;

type Tcp = BoxCloneSyncService<Uri, TokioIo<TcpStream>, io::Error>;
type Failure = Box<dyn std::error::Error + Send + Sync>;
pub(super) type Model = Client<HttpsConnector<Tcp>, reqwest::Body>;

pub(super) fn client() -> Model {
    let tcp = Tcp::new(tower::service_fn(connect));
    let https = HttpsConnectorBuilder::new()
        .with_webpki_roots()
        .https_only()
        .enable_http1()
        .enable_http2()
        .wrap_connector(tcp);
    build(https, false)
}

#[cfg(test)]
pub(super) fn test_h2_client() -> Model {
    let https = HttpsConnectorBuilder::new()
        .with_webpki_roots()
        .https_or_http()
        .enable_http2()
        .wrap_connector(Tcp::new(tower::service_fn(connect)));
    build(https, true)
}

fn build(https: HttpsConnector<Tcp>, h2_only: bool) -> Model {
    Client::builder(TokioExecutor::new())
        .http2_only(h2_only)
        .pool_timer(TokioTimer::new())
        .pool_idle_timeout(Duration::from_secs(90))
        // Leave space for framing and TLS overhead inside one advertised segment.
        .http2_initial_stream_window_size(768)
        .build(https)
}

async fn connect(uri: Uri) -> io::Result<TokioIo<TcpStream>> {
    let host = uri.host().ok_or(io::ErrorKind::InvalidInput)?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let mut last = io::Error::from(io::ErrorKind::AddrNotAvailable);
    for addr in lookup_host((host, uri.port_u16().unwrap_or(443))).await? {
        let socket = if addr.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        };
        let socket = match socket {
            Ok(socket) => socket,
            Err(error) => {
                last = error;
                continue;
            }
        };
        // Advertise a bounded segment before the SYN. HTTP flow control starts later.
        #[cfg(target_os = "linux")]
        {
            let sock = socket2::SockRef::from(&socket);
            sock.set_tcp_mss(1024)?;
            sock.set_tcp_user_timeout(Some(Duration::from_secs(30)))?;
        }
        match socket.connect(addr).await {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                return Ok(TokioIo::new(stream));
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[tokio::test]
async fn production_connector_refuses_plaintext_before_connecting() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let request = reqwest::Request::new(reqwest::Method::GET, url.parse().unwrap());
    let err = execute(&client(), request, false).await.unwrap_err();
    assert!(err
        .downcast_ref::<hyper_util::client::legacy::Error>()
        .unwrap()
        .is_connect());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), listener.accept())
            .await
            .is_err()
    );
}

pub(super) async fn execute(
    client: &Model,
    request: reqwest::Request,
    retry_unprocessed: bool,
) -> Result<reqwest::Response, Failure> {
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut attempts = 0;
    let response = loop {
        let outbound = request
            .try_clone()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let result = timeout_at(deadline, client.request(outbound.try_into()?)).await?;
        match result {
            Ok(response) => break response,
            Err(error) => {
                // A platform mutation must never be replayed, even after a stream refusal.
                if !retry_unprocessed || attempts >= 2 {
                    return Err(Box::new(error));
                }
                let safe = super::causes(&error).1.is_some_and(|e| {
                    e.is_remote()
                        && ((e.is_reset() && e.reason() == Some(h2::Reason::REFUSED_STREAM))
                            || (e.is_go_away() && e.reason() == Some(h2::Reason::NO_ERROR)))
                });
                if !safe {
                    return Err(Box::new(error));
                }
                attempts += 1;
            }
        }
    };
    Ok(response
        .map(|body| {
            let data = axum::body::Body::new(body).into_data_stream();
            reqwest::Body::wrap_stream(futures_util::stream::try_unfold(
                data,
                move |mut data| async move {
                    let chunk = timeout_at(deadline, data.next()).await?.transpose()?;
                    Ok::<_, Failure>(chunk.map(|bytes| (bytes, data)))
                },
            ))
        })
        .into())
}
