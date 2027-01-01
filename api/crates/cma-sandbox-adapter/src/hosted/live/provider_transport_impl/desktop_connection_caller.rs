use crate::desktop_socket::{
    desktop_request, open_desktop_direct, open_desktop_native, DesktopSocket, DesktopSocketError,
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{AdapterError, DesktopConnection, DesktopConnectionHandle, DesktopFrame, RuntimeHandle};

use super::super::{ProviderHostedControlTransport, RuntimeDiscovery, CONNECT_DEADLINE};

// formal: blocked — Open the selected Runtime's original Desktop route. | Native stream admission and Tungstenite handshake | Hold the stream permit through the same handshake and preserve the original route and refusal. | hosted::live::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
pub(super) async fn open_desktop_connection(
    transport: &ProviderHostedControlTransport,
    handle: &RuntimeHandle,
) -> crate::Result<DesktopConnectionHandle> {
    let endpoint = transport.endpoint(handle).await?;
    let stream = match &transport.client {
        RuntimeDiscovery::AgentSandbox(_) => Some(
            transport
                .native_stream(&endpoint, crate::agent_sandbox::native::RuntimeStreamKind::DESKTOP)
                .await?,
        ),
        RuntimeDiscovery::Provider(_) => None,
    };
    let url = endpoint.desktop()?;
    let (name, token) = transport.auth_header(&endpoint);
    let request = desktop_request(&url, name, token).map_err(desktop_error)?;
    let connection: DesktopConnectionHandle = match stream {
        Some(stream) => Box::new(Connection(
            open_desktop_native(request, stream, CONNECT_DEADLINE)
                .await
                .map_err(desktop_error)?,
        )),
        None => Box::new(Connection(
            open_desktop_direct(request, CONNECT_DEADLINE)
                .await
                .map_err(desktop_error)?,
        )),
    };
    Ok(connection)
}

// formal: blocked — Translate each concrete lower error to its original Layer 3 error. | AdapterError string construction | Retain all four original messages and variants. | hosted::live::provider_transport::desktop::retained_provider_legacy_desktop_refuses_without_retry_or_redirect
fn desktop_error(error: DesktopSocketError) -> AdapterError {
    match error {
        DesktopSocketError::InvalidRequest => {
            AdapterError::Rejected("runtime desktop request is invalid".into())
        }
        DesktopSocketError::InvalidToken => {
            AdapterError::Rejected("runtime token is not a valid header".into())
        }
        DesktopSocketError::TimedOut => {
            AdapterError::Unavailable("runtime desktop connection timed out".into())
        }
        DesktopSocketError::ConnectFailed => {
            AdapterError::Unavailable("runtime desktop WebSocket failed".into())
        }
    }
}

struct Connection<S>(DesktopSocket<S>);

#[async_trait::async_trait]
impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> DesktopConnection for Connection<S> {
    // formal: blocked — Forward the socket's exact frame and end marker. | Tungstenite error bridge | Convert only the library refusal to the existing Layer 3 message. | hosted::live::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
    async fn recv(&mut self) -> crate::Result<Option<DesktopFrame>> {
        self.0
            .recv()
            .await
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))
    }

    // formal: blocked — Forward the original frame to the existing socket. | Tungstenite error bridge | Convert only the library refusal to the existing Layer 3 message. | hosted::live::provider_transport::desktop::retained_provider_legacy_desktop_authenticates_and_exchanges_frames
    async fn send(&mut self, frame: DesktopFrame) -> crate::Result<()> {
        self.0
            .send(frame)
            .await
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))
    }
}
