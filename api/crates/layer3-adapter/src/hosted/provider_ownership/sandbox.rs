use super::*;
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH,
    SANDBOX_RECEIVER_LEASE_MS,
};

impl ProviderHostedControlTransport {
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
            || reply.valid_for_ms != SANDBOX_RECEIVER_LEASE_MS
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
            let endpoint = self.endpoint(handle).await?;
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
                if !response.status.is_success() {
                    return Err(rejected());
                }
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
                if !response.status().is_success() {
                    return Err(rejected());
                }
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
            serde_json::from_slice(&bytes).map_err(|_| rejected())
        };
        tokio::time::timeout(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS), exchange)
            .await
            .map_err(|_| AdapterError::Unavailable("Sandbox ownership exchange timed out".into()))?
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
        for replaced in [false, true] {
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
                        serde_json::json!({"owner": expected, "nonce": nonce, "valid_for_ms": SANDBOX_RECEIVER_LEASE_MS})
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
            let challenge = transport
                .challenge_sandbox_owner(&handle, &owner)
                .await
                .unwrap();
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

    #[tokio::test]
    async fn acknowledged_sandbox_owner_reaches_slotless_native_mutation() {
        use crate::hosted::control_correlation::prepared_install_sha256;
        use crate::hosted::provider_transport::native_transport::tests::Fixture;
        use crate::hosted::{
            with_acknowledged_sandbox_owner, HostedMutation, HostedMutationReceipt,
        };
        use crate::owner_protocol::{OWNER_HEADER, SANDBOX_OWNER_HEADER};
        use crate::wire::{v4, FencedReceipt, FencedRequest};

        let listener = listener().await;
        let (_fixture, transport, endpoint) =
            Fixture::forward_to(listener.local_addr().unwrap()).await;
        let (handle, _) = endpoint.native_binding().unwrap();
        let token = endpoint.control_token().unwrap().to_owned();
        let owner = SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: v4::RuntimeIdentity {
                sandbox_id: "sandbox-fixture".into(),
                generation: 3,
                boot_id: "fixture-boot".into(),
                home_identity: "a".repeat(43),
            },
            instance_id: "fixture-member".into(),
            epoch: 7,
        };
        let expected_challenge = SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: uuid::Uuid::new_v4().to_string(),
            valid_for_ms: SANDBOX_RECEIVER_LEASE_MS,
        };
        let expected_confirmation = SandboxOwnerConfirmation {
            owner: owner.clone(),
            nonce: expected_challenge.nonce.clone(),
        };
        let expected_acknowledgement = SandboxOwnerAcknowledgement {
            owner: owner.clone(),
        };
        let fence = 9;
        let bootstrap = FencedRequest::new_v4(
            fence,
            v4::BootstrapPreparedRuntimePayload {
                rt_op_id: "b".repeat(64),
                install: v4::CommandPlan {
                    commands: vec![],
                    timeout_seconds: 1,
                    total_timeout_seconds: 2,
                    output_limit_bytes: 1024,
                },
            },
            v4::MutationProvenance {
                originating_fence: fence,
                runtime: owner.runtime.clone(),
                workspace_id: None,
            },
        );
        let receipt = FencedReceipt::new(
            fence,
            v4::BootstrapPreparedRuntimeReceipt {
                rt_op_id: bootstrap.request.rt_op_id.clone(),
                install_request_sha256: prepared_install_sha256(&bootstrap.request.install),
                install_commands: vec![],
            },
        );
        let exchanges = [
            (
                SANDBOX_OWNER_CHALLENGE_PATH,
                serde_json::to_value(&owner).unwrap(),
                None,
                json_response(&expected_challenge),
            ),
            (
                SANDBOX_OWNER_CONFIRM_PATH,
                serde_json::to_value(&expected_confirmation).unwrap(),
                None,
                json_response(&expected_acknowledgement),
            ),
            (
                v4::BOOTSTRAP_PREPARED_RUNTIME_PATH,
                serde_json::to_value(&bootstrap).unwrap(),
                Some(owner.clone()),
                json_response(&receipt),
            ),
        ];
        let server = tokio::spawn(async move {
            for (path, expected_body, expected_owner, response) in exchanges {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = request_text(read_request(&mut stream).await);
                let (headers, body) = request.split_once("\r\n\r\n").unwrap();
                assert!(headers.starts_with(&format!("POST {path} ")));
                let headers = headers.lines().filter_map(|line| line.split_once(':'));
                assert!(headers.clone().any(|(name, value)| {
                    name.eq_ignore_ascii_case("x-cma-runtime-token")
                        && value.trim() == token.as_str()
                }));
                assert!(!headers
                    .clone()
                    .any(|(name, _)| name.eq_ignore_ascii_case(OWNER_HEADER)));
                let mut sandbox_owner = headers
                    .filter(|(name, _)| name.eq_ignore_ascii_case(SANDBOX_OWNER_HEADER))
                    .map(|(_, value)| SandboxTransportOwner::from_header(value.trim()).unwrap());
                assert_eq!(sandbox_owner.next(), expected_owner);
                assert!(sandbox_owner.next().is_none());
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(body).unwrap(),
                    expected_body
                );
                stream.write_all(&response).await.unwrap();
            }
        });
        let challenge = transport
            .challenge_sandbox_owner(handle, &owner)
            .await
            .unwrap();
        assert_eq!(challenge, expected_challenge);
        let acknowledged = transport
            .confirm_sandbox_owner(
                handle,
                &SandboxOwnerConfirmation {
                    owner: challenge.owner,
                    nonce: challenge.nonce,
                },
            )
            .await
            .unwrap();
        assert_eq!(acknowledged, expected_acknowledgement);
        let mutation = HostedMutation::BootstrapPrepared(bootstrap);
        let actual = with_acknowledged_sandbox_owner(
            handle,
            &acknowledged,
            transport.exchange_mutation(handle, &mutation),
        )
        .await
        .unwrap();
        assert_eq!(actual, HostedMutationReceipt::BootstrapPrepared(receipt));
        server.await.unwrap();
    }
}
