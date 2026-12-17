use crate::{AdapterError, RuntimeHandle};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub(super) async fn open_desktop_connection(
    transport: &super::super::ProviderHostedControlTransport,
    handle: &RuntimeHandle,
) -> crate::Result<crate::DesktopConnectionHandle> {
    let endpoint = transport.endpoint(handle).await?;
    let stream = match &transport.client {
        super::super::RuntimeDiscovery::AgentSandbox(_) => Some(
            transport
                .native_stream(&endpoint, crate::agent_sandbox::RuntimeStreamKind::Desktop)
                .await?,
        ),
        super::super::RuntimeDiscovery::Provider(_) => None,
    };
    let mut request = endpoint
        .desktop()?
        .as_str()
        .into_client_request()
        .map_err(|_| AdapterError::Rejected("runtime desktop request is invalid".into()))?;
    let (name, token) = transport.auth_header(&endpoint);
    let mut header = http::HeaderValue::from_str(token)
        .map_err(|_| AdapterError::Rejected("runtime token is not a valid header".into()))?;
    header.set_sensitive(true);
    request.headers_mut().insert(name, header);
    let config = WebSocketConfig {
        max_message_size: Some(8 * 1024 * 1024),
        max_frame_size: Some(8 * 1024 * 1024),
        ..WebSocketConfig::default()
    };
    let connected = async {
        let connection: crate::DesktopConnectionHandle = if let Some(stream) = stream {
            let (socket, _) =
                tokio_tungstenite::client_async_with_config(request, stream, Some(config)).await?;
            Box::new(TungsteniteDesktopConnection { socket })
        } else {
            let (socket, _) =
                tokio_tungstenite::connect_async_with_config(request, Some(config), false).await?;
            Box::new(TungsteniteDesktopConnection { socket })
        };
        Ok::<_, tokio_tungstenite::tungstenite::Error>(connection)
    };
    tokio::time::timeout(super::super::CONNECT_DEADLINE, connected)
        .await
        .map_err(|_| AdapterError::Unavailable("runtime desktop connection timed out".into()))?
        .map_err(|_| AdapterError::Unavailable("runtime desktop WebSocket failed".into()))
}

pub(super) struct TungsteniteDesktopConnection<S> {
    pub(super) socket: tokio_tungstenite::WebSocketStream<S>,
}

#[async_trait::async_trait]
impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static>
    crate::DesktopConnection for TungsteniteDesktopConnection<S>
{
    async fn recv(&mut self) -> crate::Result<Option<crate::DesktopFrame>> {
        use futures_util::StreamExt as _;
        let Some(message) = self.socket.next().await else {
            return Ok(None);
        };
        let message = message
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))?;
        Ok(Some(match message {
            tokio_tungstenite::tungstenite::Message::Binary(bytes) => {
                crate::DesktopFrame::Binary(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Text(text) => {
                crate::DesktopFrame::Text(text.to_string())
            }
            tokio_tungstenite::tungstenite::Message::Ping(bytes) => {
                crate::DesktopFrame::Ping(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Pong(bytes) => {
                crate::DesktopFrame::Pong(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Close(_) => crate::DesktopFrame::Close,
            _ => return Ok(None),
        }))
    }

    async fn send(&mut self, frame: crate::DesktopFrame) -> crate::Result<()> {
        use futures_util::SinkExt as _;
        let message = match frame {
            crate::DesktopFrame::Binary(bytes) => {
                tokio_tungstenite::tungstenite::Message::Binary(bytes)
            }
            crate::DesktopFrame::Text(text) => tokio_tungstenite::tungstenite::Message::Text(text),
            crate::DesktopFrame::Ping(bytes) => {
                tokio_tungstenite::tungstenite::Message::Ping(bytes)
            }
            crate::DesktopFrame::Pong(bytes) => {
                tokio_tungstenite::tungstenite::Message::Pong(bytes)
            }
            crate::DesktopFrame::Close => tokio_tungstenite::tungstenite::Message::Close(None),
        };
        self.socket
            .send(message)
            .await
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))
    }
}
