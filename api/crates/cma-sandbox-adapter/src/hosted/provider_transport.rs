//! Open the existing Hosted conversation socket on its selected transport.

use std::{convert::Infallible, future::Future, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_tungstenite::{
    tungstenite::{protocol::WebSocketConfig, Error},
    MaybeTlsStream, WebSocketStream,
};

/// Runtime data path, independent of Kubernetes resource allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeRuntimeTransport {
    #[default]
    Direct,
    KubernetesPortforward,
    KubernetesExec,
}

#[derive(Debug)]
pub enum ConversationConnectError<E> {
    Stream(E),
    TimedOut,
    Handshake(Error),
}

// formal: no decision — Set both original WebSocket limits from the supplied byte bound.
fn conversation_config(maximum: usize) -> WebSocketConfig {
    WebSocketConfig {
        max_message_size: Some(maximum),
        max_frame_size: Some(maximum),
        ..WebSocketConfig::default()
    }
}

// formal: blocked — Apply the original deadline to opening the selected native stream and the handshake. | Tokio timeout and Tungstenite native socket | Use the supplied stream when present and poll open_stream only on its absent arm. | hosted_conversation_transport::prepared_native_stream_does_not_reopen
pub async fn connect_native_conversation<S, E>(
    request: http::Request<()>,
    prepared: Option<S>,
    open_stream: impl Future<Output = Result<S, E>>,
    maximum: usize,
    deadline: Duration,
) -> Result<WebSocketStream<S>, ConversationConnectError<E>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    tokio::time::timeout(deadline, async {
        let stream = match prepared {
            Some(stream) => stream,
            None => open_stream
                .await
                .map_err(ConversationConnectError::Stream)?,
        };
        let (socket, _) = tokio_tungstenite::client_async_with_config(
            request,
            stream,
            Some(conversation_config(maximum)),
        )
        .await
        .map_err(ConversationConnectError::Handshake)?;
        Ok(socket)
    })
    .await
    .map_err(|_| ConversationConnectError::TimedOut)?
}

// formal: blocked — Open the original provider conversation request against the supplied deadline. | Tokio timeout and Tungstenite TLS connection | Retain the exact handshake error or the original timeout before returning a socket. | hosted_conversation_transport::provider_connection_preserves_the_handshake_error
pub async fn connect_provider_conversation(
    request: http::Request<()>,
    maximum: usize,
    deadline: Duration,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, ConversationConnectError<Infallible>> {
    let (socket, _) = tokio::time::timeout(
        deadline,
        tokio_tungstenite::connect_async_with_config(
            request,
            Some(conversation_config(maximum)),
            false,
        ),
    )
    .await
    .map_err(|_| ConversationConnectError::TimedOut)?
    .map_err(ConversationConnectError::Handshake)?;
    Ok(socket)
}
