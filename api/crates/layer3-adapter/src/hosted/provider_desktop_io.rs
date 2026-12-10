use super::*;
use futures_util::{SinkExt, StreamExt};
use serde::{de::DeserializeOwned, Serialize};
use tokio_tungstenite::tungstenite::Message;

impl Captured {
    pub(super) async fn current(
        &self,
        transport: &ProviderHostedControlTransport,
    ) -> crate::Result<()> {
        let (identity, _) = transport.native_endpoint_state(&self.handle).await;
        if identity != self.identity {
            return Err(refused());
        }
        if let Some(pod) = &self.pod {
            let RuntimeDiscovery::AgentSandbox(client) = &transport.client else {
                return Err(refused());
            };
            if client.pod_binding(&self.handle).await? != *pod {
                return Err(refused());
            }
        }
        if transport.native_endpoint_state(&self.handle).await.0 != self.identity {
            return Err(refused());
        }
        Ok(())
    }

    pub(super) async fn exchange<T: Serialize + Sync, R: DeserializeOwned>(
        &self,
        transport: &ProviderHostedControlTransport,
        action: &str,
        request: &T,
    ) -> crate::Result<R> {
        let body = serde_json::to_vec(request).map_err(|_| refused())?;
        let bytes = self
            .http(
                transport,
                self.endpoint.desktop_ownership(action)?,
                Some(body),
                Some(action),
            )
            .await?;
        serde_json::from_slice(&bytes).map_err(|_| refused())
    }

    pub(super) async fn readiness(
        &self,
        transport: &ProviderHostedControlTransport,
        expected_boot: Option<&str>,
        status_request: Option<&crate::RuntimeStatusRequest>,
    ) -> crate::Result<()> {
        let body = self
            .http(transport, self.endpoint.readiness()?, None, None)
            .await?;
        let readiness: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&body).map_err(|_| refused())?;
        if !readiness
            .get("status")
            .is_some_and(|status| status == "ready")
        {
            return Err(refused());
        }
        if let Some(boot) = expected_boot {
            match readiness.get("boot_id") {
                Some(value) if value.as_str() == Some(boot) => {}
                Some(_) => return Err(refused()),
                None => {
                    // Retained supervisors prove their boot through the original control API.
                    let request = status_request.ok_or_else(refused)?;
                    self.prove_legacy_boot(transport, request, boot).await?;
                }
            }
        }
        // An older receiver's omitted desktop field carries no readiness assertion.
        let Some(desktop) = readiness.get("desktop") else {
            return Ok(());
        };
        match desktop.as_str() {
            Some("ready") => Ok(()),
            Some(DESKTOP_STATE_STARTING | "restarting") => Err(AdapterError::DesktopStarting),
            Some(DESKTOP_STATE_FAILED) => Err(AdapterError::DesktopFailed),
            _ => Err(refused()),
        }
    }

    async fn prove_legacy_boot(
        &self,
        transport: &ProviderHostedControlTransport,
        request: &crate::RuntimeStatusRequest,
        boot: &str,
    ) -> crate::Result<()> {
        request.validate().map_err(|_| refused())?;
        if self.identity.sandbox_id.as_deref() != Some(request.sandbox_id.as_str()) {
            return Err(refused());
        }
        let frame = crate::wire::RequestFrame::RuntimeStatus(request.clone());
        let body = serde_json::to_vec(&frame).map_err(|_| refused())?;
        let response = self
            .http(transport, self.endpoint.control()?, Some(body), None)
            .await?;
        let crate::wire::ResponseFrame::RuntimeStatus(status) =
            serde_json::from_slice(&response).map_err(|_| refused())?
        else {
            return Err(refused());
        };
        status.validate_for(request).map_err(|_| refused())?;
        if status.boot_id != boot {
            return Err(refused());
        }
        Ok(())
    }

    async fn http(
        &self,
        transport: &ProviderHostedControlTransport,
        url: url::Url,
        body: Option<Vec<u8>>,
        ownership_action: Option<&str>,
    ) -> crate::Result<Vec<u8>> {
        const LIMIT: usize = 8192;
        self.current(transport).await?;
        let is_challenge = ownership_action == Some("challenge");
        let bytes = if self.endpoint.native_binding().is_some() {
            let method = if body.is_some() {
                http::Method::POST
            } else {
                http::Method::GET
            };
            let response = transport
                .native_http_for(
                    &self.endpoint,
                    method,
                    url,
                    body.unwrap_or_default(),
                    LIMIT,
                    (
                        native_pool::NativeHttpLane::Control,
                        RuntimeWorkloadClass::Control,
                    ),
                )
                .await?;
            if !response.status.is_success() {
                if ownership_action.is_none() {
                    return Err(refused());
                }
                if response.desktop_state == Some(DESKTOP_STATE_STARTING) && is_challenge {
                    self.current(transport).await?;
                }
                return Err(http_refusal(response.desktop_state, is_challenge));
            }
            response.recycle().await?
        } else {
            let (name, credential) = transport.auth_header(&self.endpoint);
            let request = match body {
                Some(body) => transport
                    .desktop_http
                    .post(url)
                    .header(http::header::CONTENT_TYPE, "application/json")
                    .body(body),
                None => transport.desktop_http.get(url),
            }
            .header(name, credential);
            if is_challenge {
                diagnostics::challenge_post_started();
            }
            let mut response = request.send().await.map_err(|_| refused())?;
            if is_challenge {
                diagnostics::challenge_post_response(response.status(), response.headers());
            }
            if !response.status().is_success() {
                if ownership_action.is_none() {
                    return Err(refused());
                }
                let state = if response.status() == http::StatusCode::SERVICE_UNAVAILABLE {
                    desktop_refusal_state(response.headers())
                } else {
                    None
                };
                if state == Some(DESKTOP_STATE_STARTING) && is_challenge {
                    self.current(transport).await?;
                }
                return Err(http_refusal(state, is_challenge));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| refused())? {
                if chunk.len() > LIMIT.saturating_sub(bytes.len()) {
                    return Err(refused());
                }
                bytes.extend_from_slice(&chunk);
            }
            bytes
        };
        self.current(transport).await?;
        Ok(bytes)
    }

    pub(super) async fn connect(
        &self,
        transport: &ProviderHostedControlTransport,
        owner: &DesktopOwnership,
        control: Arc<dyn DesktopOwnershipControl>,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        diagnostics::observe("assignment_recheck", self.current(transport)).await?;
        let mut request = self
            .endpoint
            .desktop()?
            .as_str()
            .into_client_request()
            .map_err(|_| refused())?;
        let (name, credential) = transport.auth_header(&self.endpoint);
        let mut credential = http::HeaderValue::from_str(credential).map_err(|_| refused())?;
        credential.set_sensitive(true);
        request.headers_mut().insert(name, credential);
        let mut header =
            http::HeaderValue::from_str(&serde_json::to_string(owner).map_err(|_| refused())?)
                .map_err(|_| refused())?;
        header.set_sensitive(true);
        request.headers_mut().insert(DESKTOP_OWNER_HEADER, header);
        if let Some(attempt_id) = diagnostics::current() {
            let value = http::HeaderValue::from_str(&attempt_id.to_string())
                .expect("generated UUID is a valid header value");
            request
                .headers_mut()
                .insert(diagnostics::ATTEMPT_HEADER, value);
        }
        let config = WebSocketConfig {
            max_message_size: Some(8 * 1024 * 1024),
            max_frame_size: Some(8 * 1024 * 1024),
            ..WebSocketConfig::default()
        };
        let connection: crate::DesktopConnectionHandle = if self.endpoint.native_binding().is_some()
        {
            let (_wake, slot) = {
                let slot = diagnostics::observe(
                    "native_stream_setup",
                    transport.native_slot(&self.endpoint),
                )
                .await?;
                (native_pool::session::NotifyOnDrop(slot.wake_handle()), slot)
            };
            let mut cancelled = slot.cancellation();
            let handshake = async {
                let stream = diagnostics::observe(
                    "native_stream_setup",
                    transport.native_stream(&self.endpoint, RuntimeStreamKind::Desktop),
                )
                .await?;
                // Preparation can await Kubernetes while the assignment changes.
                // Keep this exact stream and revalidate before sending credentials.
                diagnostics::observe("assignment_recheck", self.current(transport)).await?;
                let mut stage = diagnostics::Stage::new("runtime_websocket_handshake");
                let handshake =
                    tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                        .await;
                observe_handshake(&mut stage, &handshake);
                diagnostics::observe("assignment_recheck", self.current(transport)).await?;
                handshake.map_err(handshake_failure)
            };
            let (socket, _) = tokio::select! { biased;
                _ = cancelled.wait_for(|cancelled| *cancelled) => {
                    diagnostics::Stage::new("assignment_recheck")
                        .fail("cancelled", diagnostics::RuntimeRefusal::default());
                    return Err(refused());
                },
                result = handshake => result?,
            };
            Box::new(Connection { socket, control })
        } else {
            let mut stage = diagnostics::Stage::new("runtime_websocket_handshake");
            let handshake =
                tokio_tungstenite::connect_async_with_config(request, Some(config), true).await;
            observe_handshake(&mut stage, &handshake);
            diagnostics::observe("assignment_recheck", self.current(transport)).await?;
            let (socket, _) = handshake.map_err(handshake_failure)?;
            Box::new(Connection { socket, control })
        };
        Ok(connection)
    }
}

fn http_refusal(desktop_state: Option<&str>, is_challenge: bool) -> AdapterError {
    match desktop_state {
        Some(DESKTOP_STATE_FAILED) => AdapterError::DesktopFailed,
        Some(DESKTOP_STATE_STARTING) if is_challenge => AdapterError::DesktopStarting,
        _ => refused(),
    }
}

fn observe_handshake<T>(
    stage: &mut diagnostics::Stage,
    result: &Result<T, tokio_tungstenite::tungstenite::Error>,
) {
    use tokio_tungstenite::tungstenite::Error;

    match result {
        Ok(_) => stage.finish(),
        Err(Error::Http(response)) => {
            stage.fail("runtime_http_refused", redacted_refusal(response));
        }
        Err(_) => stage.fail("no_http_response", diagnostics::RuntimeRefusal::default()),
    }
}

fn failed_desktop_header(headers: &http::HeaderMap) -> bool {
    is_failed_desktop_header(headers)
}

fn redacted_refusal(response: &http::Response<Option<Vec<u8>>>) -> diagnostics::RuntimeRefusal {
    let headers = response.headers();
    let desktop_state = failed_desktop_header(headers).then_some(DESKTOP_STATE_FAILED);
    let retry_after_seconds = headers
        .get(http::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    let code = response
        .body()
        .as_deref()
        .filter(|body| body.len() <= 1024)
        .and_then(|body| serde_json::from_slice::<serde_json::Value>(body).ok())
        .and_then(|body| match body.get("code")?.as_str()? {
            "desktop_unavailable" => Some("desktop_unavailable"),
            "desktop_ownership_stale" => Some("desktop_ownership_stale"),
            "desktop_ownership_unavailable" => Some("desktop_ownership_unavailable"),
            _ => None,
        });
    diagnostics::RuntimeRefusal {
        status: Some(response.status().as_u16()),
        code,
        desktop_state,
        retry_after_seconds,
    }
}

fn handshake_failure(error: tokio_tungstenite::tungstenite::Error) -> AdapterError {
    if let tokio_tungstenite::tungstenite::Error::Http(response) = error {
        if response.status() == http::StatusCode::SERVICE_UNAVAILABLE
            && failed_desktop_header(response.headers())
        {
            return AdapterError::DesktopFailed;
        }
    }
    refused()
}

#[cfg(test)]
#[test]
fn runtime_handshake_diagnostics_allowlist_failure_fields() {
    let response = http::Response::builder()
        .status(503)
        .header(DESKTOP_STATE_HEADER, "failed")
        .header(http::header::RETRY_AFTER, "3")
        .body(Some(
            br#"{"code":"desktop_unavailable","detail":"synthetic private text"}"#.to_vec(),
        ))
        .unwrap();
    let observed = redacted_refusal(&response);
    assert_eq!(observed.status, Some(503));
    assert_eq!(observed.code, Some("desktop_unavailable"));
    assert_eq!(observed.desktop_state, Some("failed"));
    assert_eq!(observed.retry_after_seconds, Some(3));

    let response = http::Response::builder()
        .status(503)
        .header(DESKTOP_STATE_HEADER, "failed")
        .header(DESKTOP_STATE_HEADER, "synthetic-private-value")
        .header(http::header::RETRY_AFTER, "synthetic-private-value")
        .body(Some(br#"{"code":"synthetic-private-value"}"#.to_vec()))
        .unwrap();
    let observed = redacted_refusal(&response);
    assert_eq!(observed.status, Some(503));
    assert_eq!(observed.code, None);
    assert_eq!(observed.desktop_state, None);
    assert_eq!(observed.retry_after_seconds, None);
}

struct Connection<S> {
    socket: tokio_tungstenite::WebSocketStream<S>,
    control: Arc<dyn DesktopOwnershipControl>,
}

#[async_trait::async_trait]
impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static>
    crate::DesktopConnection for Connection<S>
{
    fn ownership_control(&self) -> Option<Arc<dyn DesktopOwnershipControl>> {
        Some(self.control.clone())
    }
    async fn recv(&mut self) -> crate::Result<Option<crate::DesktopFrame>> {
        let Some(frame) = self.socket.next().await else {
            return Ok(None);
        };
        Ok(Some(match frame.map_err(|_| refused())? {
            Message::Binary(bytes) => crate::DesktopFrame::Binary(bytes),
            Message::Text(text) => crate::DesktopFrame::Text(text),
            Message::Ping(bytes) => crate::DesktopFrame::Ping(bytes),
            Message::Pong(bytes) => crate::DesktopFrame::Pong(bytes),
            Message::Close(_) => crate::DesktopFrame::Close,
            _ => return Ok(None),
        }))
    }
    async fn send(&mut self, frame: crate::DesktopFrame) -> crate::Result<()> {
        let frame = match frame {
            crate::DesktopFrame::Binary(bytes) => Message::Binary(bytes),
            crate::DesktopFrame::Text(text) => Message::Text(text),
            crate::DesktopFrame::Ping(bytes) => Message::Ping(bytes),
            crate::DesktopFrame::Pong(bytes) => Message::Pong(bytes),
            crate::DesktopFrame::Close => Message::Close(None),
        };
        self.socket.send(frame).await.map_err(|_| refused())
    }
}
