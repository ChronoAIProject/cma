use std::time::Duration;

#[cfg(target_os = "linux")]
use std::{fs::File, path::Path, sync::Arc};

#[cfg(target_os = "linux")]
use cma_runtime::desktop_transport_plan::{
    display_destination, listener_backend, listener_publication, listener_ready_marker,
    DisplayDestination, ListenerBackend,
};
use cma_runtime::desktop_transport_plan::{
    display_handshake, display_upgrade, display_within_deadline,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use super::DesktopGeneration;

#[cfg(target_os = "linux")]
mod owned_listener;
#[cfg(target_os = "linux")]
pub(super) use owned_listener::OwnedListener;
#[cfg(target_os = "linux")]
pub(super) mod token_map;

#[cfg(target_os = "linux")]
pub(super) struct DisplayBinding {
    proxy: OwnedListener,
    backend: Arc<OwnedListener>,
}

pub(crate) use cma_runtime::desktop_transport_plan::DISPLAY_URL;

pub(crate) trait DisplayIo: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> DisplayIo for T {}

pub(crate) type Display = tokio_tungstenite::WebSocketStream<Box<dyn DisplayIo>>;

#[derive(Clone, Copy, Debug)]
pub(crate) enum DisplayOpenFailure {
    #[cfg(target_os = "linux")]
    ListenerIdentity,
    ListenerConnect,
    WebSocketHandshake,
    Deadline,
}

impl DisplayOpenFailure {
    pub(crate) fn stage(self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::ListenerIdentity => "rfb_listener_identity",
            Self::ListenerConnect => "display_listener_connect",
            Self::WebSocketHandshake => "local_websocket_handshake",
            Self::Deadline => "display_connect",
        }
    }
}

pub(crate) async fn connect(
    generation: &DesktopGeneration,
    display: &str,
) -> Result<Display, DisplayOpenFailure> {
    #[cfg(target_os = "linux")]
    use DisplayOpenFailure::ListenerIdentity;
    use DisplayOpenFailure::{Deadline, ListenerConnect, WebSocketHandshake};

    let observed = tokio::time::timeout(Duration::from_secs(5), async {
        #[cfg(target_os = "linux")]
        let display = match display_destination(generation.listener.as_deref(), display) {
            DisplayDestination::Guarded { binding, url } => {
                binding
                    .backend
                    .check_current()
                    .map_err(|_| ListenerIdentity)?;
                let socket = binding.proxy.connect().await.map_err(|_| ListenerConnect)?;
                let upstream = handshake(socket, generation.token(), url)
                    .await
                    .map_err(|_| WebSocketHandshake)?;
                binding
                    .backend
                    .check_current()
                    .map_err(|_| ListenerIdentity)?;
                return Ok(upstream);
            }
            DisplayDestination::Configured(url) => url,
        };
        let uri: axum::http::Uri = display.parse().map_err(|_| ListenerConnect)?;
        let authority = uri.authority().ok_or(ListenerConnect)?;
        let socket = tokio::net::TcpStream::connect(authority.as_str())
            .await
            .map_err(|_| ListenerConnect)?;
        socket.set_nodelay(true).map_err(|_| ListenerConnect)?;
        handshake(socket, generation.token(), display)
            .await
            .map_err(|_| WebSocketHandshake)
    })
    .await;
    display_within_deadline(observed, Deadline)
}

// formal: core — Set the checked request limits and credential and retain the upgraded stream. | desktop_transport_plan::display_handshake
async fn handshake(
    socket: impl DisplayIo + 'static,
    token: &str,
    display: &str,
) -> Result<Display, ()> {
    let plan = display_handshake(display, token);
    let config = WebSocketConfig {
        max_message_size: Some(plan.message_limit),
        max_frame_size: Some(plan.frame_limit),
        ..WebSocketConfig::default()
    };
    let mut request = plan.url.into_client_request().map_err(|_| ())?;
    let mut credential: axum::http::HeaderValue = plan.credential.parse().map_err(|_| ())?;
    credential.set_sensitive(plan.sensitive);
    request.headers_mut().insert(plan.header, credential);
    let observed = tokio_tungstenite::client_async_with_config(
        request,
        Box::new(socket) as Box<dyn DisplayIo>,
        Some(config),
    )
    .await;
    display_upgrade(observed)
}

#[cfg(target_os = "linux")]
pub(super) async fn authenticate(
    token: &str,
    directory: &Path,
    leader: i32,
    token_map: &File,
    backend: &mut Option<Arc<OwnedListener>>,
    stage: &mut &'static str,
) -> Result<DisplayBinding, ()> {
    let observed = tokio::time::timeout(Duration::from_secs(5), async {
        *stage = "rfb_listener_identity";
        let backend = match listener_backend(backend.as_ref()) {
            ListenerBackend::Reuse(existing) => existing.clone(),
            ListenerBackend::Discover(socket) => {
                let path = directory.join(socket);
                let (bound, _) = OwnedListener::discover(&path, leader)
                    .await
                    .map_err(|_| ())?;
                // Each websockify worker opens this descriptor-backed address.
                // Replacing the pathname cannot retarget those connections.
                token_map::seal(token_map, token, &bound.pinned_endpoint()).map_err(|_| ())?;
                let bound = Arc::new(bound);
                *backend = Some(bound.clone());
                bound
            }
        };
        backend.check_current().map_err(|_| ())?;
        *stage = "listener_authority";
        let plan = listener_publication(directory);
        let published = plan.directory.join(plan.ready_marker);
        if let Some(open) = listener_ready_marker(published.is_file(), published) {
            std::fs::File::create(open).map_err(|_| ())?;
        }
        *stage = "display_listener_connect";
        let (proxy, socket) =
            OwnedListener::discover(&plan.directory.join(plan.proxy_socket), leader)
                .await
                .map_err(|_| ())?;
        *stage = "local_websocket_handshake";
        let mut stream = handshake(socket, token, DISPLAY_URL).await?;
        *stage = "rfb_greeting";
        display_greeting(&mut stream).await?;
        *stage = "rfb_listener_identity";
        backend.check_current().map_err(|_| ())?;
        Ok(DisplayBinding { proxy, backend })
    })
    .await;
    display_within_deadline(observed, ())
}

#[cfg(any(target_os = "linux", test))]
async fn display_greeting(stream: &mut Display) -> Result<(), ()> {
    use futures_util::StreamExt as _;
    use tokio_tungstenite::tungstenite::Message;

    // The peer is already verified. The VNC greeting confirms that its
    // authenticated proxy can also reach the display it serves.
    let mut banner = [0; 12];
    let mut received = 0;
    while received < banner.len() {
        match stream.next().await {
            Some(Ok(Message::Binary(bytes))) => {
                let count = bytes.len().min(banner.len() - received);
                banner[received..received + count].copy_from_slice(&bytes[..count]);
                received += count;
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            _ => return Err(()),
        }
    }
    if cma_runtime::desktop_process_identity::desktop_greeting_valid(banner) {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt as _;
    use tokio_tungstenite::tungstenite::handshake::server::{
        Callback, ErrorResponse, Request, Response,
    };
    use tokio_tungstenite::tungstenite::Message;

    struct CurrentToken;

    impl Callback for CurrentToken {
        fn on_request(
            self,
            request: &Request,
            response: Response,
        ) -> Result<Response, ErrorResponse> {
            if request
                .headers()
                .get("host")
                .is_some_and(|host| host == "current")
            {
                Ok(response)
            } else {
                Err(axum::http::Response::builder()
                    .status(403)
                    .body(None)
                    .unwrap())
            }
        }
    }

    #[tokio::test]
    async fn authenticating_a_generation_requires_its_token_and_a_display_greeting() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = format!("ws://{}/display", listener.local_addr().unwrap());
        let listener = tokio::spawn(async move {
            for greeting in [None, Some("wrong-format"), Some("RFB 003.008\n")] {
                let (socket, _) = listener.accept().await.unwrap();
                let upgraded = tokio_tungstenite::accept_hdr_async(socket, CurrentToken).await;
                if let Some(greeting) = greeting {
                    let mut stream = upgraded.unwrap();
                    for chunk in greeting.as_bytes().chunks(4) {
                        stream.send(Message::Binary(chunk.to_vec())).await.unwrap();
                    }
                } else {
                    assert!(upgraded.is_err());
                }
            }
        });
        let old = DesktopGeneration::legacy("previous".into());
        let current = DesktopGeneration::legacy("current".into());
        assert!(connect(&old, &target).await.is_err());
        assert!(
            display_greeting(&mut connect(&current, &target).await.unwrap())
                .await
                .is_err()
        );
        assert!(
            display_greeting(&mut connect(&current, &target).await.unwrap())
                .await
                .is_ok()
        );
        listener.await.unwrap();
    }
}
