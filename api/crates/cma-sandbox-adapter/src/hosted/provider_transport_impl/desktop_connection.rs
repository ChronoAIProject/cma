use std::future::Future;
use std::time::Duration;

use cma_sandbox_contract::DesktopFrame;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest as _, handshake::client::Response, protocol::WebSocketConfig, Error,
    Message,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const MAX_DESKTOP_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopSocketError {
    InvalidRequest,
    InvalidToken,
    TimedOut,
    ConnectFailed,
}

// formal: blocked — Qualify the original URL before the exact sensitive token header. | Tungstenite and HTTP request constructors | Pass through the original header name and token, and retain which constructor refused. | desktop_socket::request_keeps_the_original_sensitive_token
pub fn desktop_request(
    url: &url::Url,
    name: &'static str,
    token: &str,
) -> Result<http::Request<()>, DesktopSocketError> {
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|_| DesktopSocketError::InvalidRequest)?;
    let mut header =
        http::HeaderValue::from_str(token).map_err(|_| DesktopSocketError::InvalidToken)?;
    header.set_sensitive(true);
    request.headers_mut().insert(name, header);
    Ok(request)
}

pub struct DesktopSocket<S> {
    socket: WebSocketStream<S>,
}

// formal: no decision — Construct the existing maximum message and frame sizes.
fn desktop_config() -> WebSocketConfig {
    WebSocketConfig {
        max_message_size: Some(MAX_DESKTOP_BYTES),
        max_frame_size: Some(MAX_DESKTOP_BYTES),
        ..WebSocketConfig::default()
    }
}

// formal: blocked — Keep timeout distinct from the observed WebSocket refusal. | Tokio timeout and Tungstenite handshake | Keep the deadline on the original handshake and construct a socket only on success. | hosted::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
async fn open_socket<S>(
    connect: impl Future<Output = Result<(WebSocketStream<S>, Response), Error>>,
    deadline: Duration,
) -> Result<DesktopSocket<S>, DesktopSocketError> {
    let (socket, _) = tokio::time::timeout(deadline, connect)
        .await
        .map_err(|_| DesktopSocketError::TimedOut)?
        .map_err(|_| DesktopSocketError::ConnectFailed)?;
    Ok(DesktopSocket { socket })
}

// formal: blocked — Open the exact request on the original direct WebSocket path. | Tungstenite client and Tokio timeout | Keep the original desktop frame cap and timeout. | hosted::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
pub async fn open_desktop_direct(
    request: http::Request<()>,
    deadline: Duration,
) -> Result<DesktopSocket<MaybeTlsStream<TcpStream>>, DesktopSocketError> {
    open_socket(
        tokio_tungstenite::connect_async_with_config(request, Some(desktop_config()), false),
        deadline,
    )
    .await
}

// formal: blocked — Open the exact request on the already-admitted native stream. | Tungstenite client and Tokio timeout | Consume the actual stream with the same frame cap and timeout. | hosted::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
pub async fn open_desktop_native<S: AsyncRead + AsyncWrite + Unpin>(
    request: http::Request<()>,
    stream: S,
    deadline: Duration,
) -> Result<DesktopSocket<S>, DesktopSocketError> {
    open_socket(
        tokio_tungstenite::client_async_with_config(request, stream, Some(desktop_config())),
        deadline,
    )
    .await
}

impl<S: AsyncRead + AsyncWrite + Unpin> DesktopSocket<S> {
    // formal: blocked — Convert only the original received desktop frame variants. | Tungstenite Stream and message representation | Pass through each Binary, Text, Ping and Pong payload, Close, end, and I/O error. | hosted::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
    pub async fn recv(&mut self) -> Result<Option<DesktopFrame>, Error> {
        let Some(message) = self.socket.next().await else {
            return Ok(None);
        };
        Ok(Some(match message? {
            Message::Binary(bytes) => DesktopFrame::Binary(bytes.to_vec()),
            Message::Text(text) => DesktopFrame::Text(text.to_string()),
            Message::Ping(bytes) => DesktopFrame::Ping(bytes.to_vec()),
            Message::Pong(bytes) => DesktopFrame::Pong(bytes.to_vec()),
            Message::Close(_) => DesktopFrame::Close,
            _ => return Ok(None),
        }))
    }

    // formal: blocked — Send the original frame on the existing socket. | Tungstenite Sink and message representation | Preserve each payload and send Close without a replacement reason. | hosted::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
    pub async fn send(&mut self, frame: DesktopFrame) -> Result<(), Error> {
        let message = match frame {
            DesktopFrame::Binary(bytes) => Message::Binary(bytes),
            DesktopFrame::Text(text) => Message::Text(text),
            DesktopFrame::Ping(bytes) => Message::Ping(bytes),
            DesktopFrame::Pong(bytes) => Message::Pong(bytes),
            DesktopFrame::Close => Message::Close(None),
        };
        self.socket.send(message).await
    }
}
