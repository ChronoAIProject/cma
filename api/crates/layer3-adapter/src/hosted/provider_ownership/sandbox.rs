use super::*;
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxOwnerWatermark, SandboxTransportOwner, SANDBOX_OWNER_CHALLENGE_PATH,
    SANDBOX_OWNER_CHALLENGE_TTL_MS, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_WATERMARK_PATH,
};

impl ProviderHostedControlTransport {
    pub(in crate::hosted::provider_transport) async fn request_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<SandboxOwnerWatermark> {
        let reply: SandboxOwnerWatermark = self
            .sandbox_owner_exchange(handle, SANDBOX_OWNER_WATERMARK_PATH, receiver)
            .await?;
        reply.validate_receiver(receiver)?;
        Ok(reply)
    }

    pub(in crate::hosted::provider_transport) async fn request_sandbox_owner_challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> crate::Result<SandboxOwnerChallenge> {
        owner.validate()?;
        let reply: SandboxOwnerChallenge = self
            .sandbox_owner_exchange(handle, SANDBOX_OWNER_CHALLENGE_PATH, owner)
            .await?;
        if &reply.owner != owner
            || reply.nonce_valid_for_ms != SANDBOX_OWNER_CHALLENGE_TTL_MS
            || uuid::Uuid::parse_str(&reply.nonce).is_err()
        {
            return Err(rejected());
        }
        Ok(reply)
    }

    pub(in crate::hosted::provider_transport) async fn acknowledge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        request: &SandboxOwnerConfirmation,
    ) -> crate::Result<SandboxOwnerAcknowledgement> {
        request.owner.validate()?;
        if uuid::Uuid::parse_str(&request.nonce).is_err() {
            return Err(rejected());
        }
        let reply: SandboxOwnerAcknowledgement = self
            .sandbox_owner_exchange(handle, SANDBOX_OWNER_CONFIRM_PATH, request)
            .await?;
        if reply.owner != request.owner {
            return Err(rejected());
        }
        Ok(reply)
    }

    async fn sandbox_owner_exchange<T: Serialize + Sync, R: DeserializeOwned>(
        &self,
        handle: &RuntimeHandle,
        path: &str,
        request: &T,
    ) -> crate::Result<R> {
        let exchange = async {
            let endpoint = self
                .endpoint_for(handle, native_pool::NativeHttpLane::Ownership)
                .await?;
            self.check_selected_receiver(&endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Confirm).error)?;

            let mut url = endpoint.control()?;
            let suffix = path.strip_prefix("/runtime/").ok_or_else(rejected)?;
            url.path_segments_mut()
                .map_err(|_| rejected())?
                .pop()
                .extend(suffix.split('/'));

            let (name, token) = self.auth_header(&endpoint);
            let bytes = if endpoint.native_binding().is_some() {
                let body = serde_json::to_vec(request).map_err(|_| rejected())?;
                let response = self
                    .native_http_for(
                        &endpoint,
                        http::Method::POST,
                        url,
                        body,
                        RESPONSE_LIMIT,
                        (
                            native_pool::NativeHttpLane::Ownership,
                            RuntimeWorkloadClass::Continuity,
                        ),
                    )
                    .await?;
                validate_sandbox_owner_status(path, response.status)?;
                response.recycle().await?
            } else {
                let response = self
                    .http
                    .post(url)
                    .header(name, token)
                    .json(request)
                    .send()
                    .await
                    .map_err(|_| {
                        AdapterError::Unavailable("Sandbox ownership exchange failed".into())
                    })?;
                validate_sandbox_owner_status(path, response.status())?;
                super::super::super::provider_http::bounded_body(response, RESPONSE_LIMIT).await?
            };
            self.check_selected_receiver(&endpoint)
                .await
                .map_err(|failure| failure.exchange_failure(Phase::Confirm).error)?;
            if matches!(&self.client, RuntimeDiscovery::Provider(_)) {
                let current = self.endpoint(handle).await?;
                if current.control()? != endpoint.control()?
                    || self.auth_header(&current) != (name, token)
                {
                    return Err(AdapterError::AccessRevoked);
                }
            }
            serde_json::from_slice(&bytes).map_err(|_| {
                if path == SANDBOX_OWNER_CHALLENGE_PATH
                    && serde_json::from_slice::<serde_json::Value>(&bytes)
                        .is_ok_and(|reply| reply.get("valid_for_ms").is_some())
                {
                    crate::RuntimeContractMismatch {
                        image: handle.as_str().into(),
                        expected: format!(
                            "{}={}",
                            crate::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL,
                            crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL
                        ),
                        found: Some(format!(
                            "{}=1",
                            crate::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL
                        )),
                    }
                    .into()
                } else {
                    rejected()
                }
            })
        };
        tokio::time::timeout(Duration::from_secs(1), exchange)
            .await
            .map_err(|_| AdapterError::Unavailable("Sandbox ownership exchange timed out".into()))?
    }
}

fn validate_sandbox_owner_status(path: &str, status: http::StatusCode) -> crate::Result<()> {
    if status.is_success() {
        Ok(())
    } else if path == SANDBOX_OWNER_WATERMARK_PATH && status == http::StatusCode::NOT_FOUND {
        Err(AdapterError::Unsupported(
            "Sandbox ownership watermark is unavailable".into(),
        ))
    } else {
        Err(rejected())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{json_response, listener, read_request, request_text};
    use super::*;
    use crate::hosted::HostedControlTransport;
    use crate::owner_protocol::OWNER_PROTOCOL_VERSION;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn sandbox_owner_confirms_through_exact_authenticated_handle() {
        for (replaced, legacy) in [(false, false), (true, false), (false, true)] {
            let listener = listener().await;
            let address = listener.local_addr().unwrap();
            let transport = ProviderHostedControlTransport::for_retained_provider(
                SandboxClient::new(format!("http://{address}"), "fixture-key"),
            )
            .unwrap();
            let owner = SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: crate::wire::v4::RuntimeIdentity {
                    sandbox_id: "sandbox-fixture".into(),
                    generation: 3,
                    boot_id: "fixture-boot".into(),
                    home_identity: "a".repeat(43),
                },
                instance_id: "fixture-member".into(),
                epoch: 7,
            };
            let expected = owner.clone();
            let nonce = uuid::Uuid::new_v4().to_string();
            let server = tokio::spawn(async move {
                let endpoint = format!("http://{address}/proxy");
                for (index, phase) in [
                    "discover",
                    "challenge",
                    "discover",
                    "discover",
                    "confirm",
                    "discover",
                ]
                .into_iter()
                .take(if legacy { 3 } else { 6 })
                .enumerate()
                {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let request = request_text(read_request(&mut stream).await);
                    assert!(request
                        .to_ascii_lowercase()
                        .contains("open-sandbox-api-key: fixture-key"));
                    let (_, body) = request.split_once("\r\n\r\n").unwrap();
                    let response = if phase == "discover" {
                        assert!(request.starts_with("GET /v1/sandboxes/runtime-fixture/endpoints/9090?use_server_proxy=true "));
                        let route = if replaced && index == 5 {
                            format!("{endpoint}-replacement")
                        } else {
                            endpoint.clone()
                        };
                        serde_json::json!({"endpoint": route})
                    } else if phase == "challenge" {
                        assert!(
                            request.starts_with("POST /proxy/runtime/manager-ownership/challenge ")
                        );
                        assert_eq!(
                            serde_json::from_str::<SandboxTransportOwner>(body).unwrap(),
                            expected
                        );
                        if legacy {
                            serde_json::json!({"owner": expected, "nonce": nonce, "valid_for_ms": 1_000})
                        } else {
                            serde_json::json!({"owner": expected, "nonce": nonce, "nonce_valid_for_ms": SANDBOX_OWNER_CHALLENGE_TTL_MS})
                        }
                    } else {
                        assert!(
                            request.starts_with("POST /proxy/runtime/manager-ownership/confirm ")
                        );
                        let request: SandboxOwnerConfirmation = serde_json::from_str(body).unwrap();
                        assert_eq!(request.owner, expected);
                        assert_eq!(request.nonce, nonce);
                        serde_json::json!({"owner": expected})
                    };
                    stream.write_all(&json_response(&response)).await.unwrap();
                }
            });
            let handle = RuntimeHandle("runtime-fixture".into());
            let challenge = transport.challenge_sandbox_owner(&handle, &owner).await;
            if legacy {
                assert!(
                    matches!(challenge, Err(AdapterError::RuntimeContractMismatch(mismatch)) if mismatch.found.as_deref() == Some("dev.chrono.cma.runtime-bootstrap=1"))
                );
                server.await.unwrap();
                continue;
            }
            let challenge = challenge.unwrap();
            let result = transport
                .confirm_sandbox_owner(
                    &handle,
                    &SandboxOwnerConfirmation {
                        owner: owner.clone(),
                        nonce: challenge.nonce,
                    },
                )
                .await;
            if replaced {
                assert_eq!(result, Err(AdapterError::AccessRevoked));
            } else {
                assert_eq!(result.unwrap().owner, owner);
            }
            server.await.unwrap();
        }
    }
}
