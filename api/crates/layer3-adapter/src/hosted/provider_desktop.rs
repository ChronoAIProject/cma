//! A challenge pins the original endpoint and assignment through confirmation.
//! No ambiguous desktop mutation is retried or rediscovered on another receiver.
use super::*;
use crate::desktop_ownership::{diagnostics, wire::*, DesktopOpenError, DesktopOwnedRuntime};
use crate::{DesktopOwnership, DesktopOwnershipChallenge, DesktopOwnershipControl};
use tokio::time::Instant;

#[path = "provider_desktop_control.rs"]
mod control;
#[path = "provider_desktop_io.rs"]
mod io;

#[derive(Clone)]
struct Captured {
    handle: RuntimeHandle,
    endpoint: RuntimeEndpoint,
    identity: NativeRuntimeIdentity,
    pod: Option<crate::agent_sandbox::PodBinding>,
}

pub(super) struct Pending {
    captured: Captured,
    challenge: DesktopOwnershipChallenge,
    deadline: Instant,
}

#[async_trait::async_trait]
impl DesktopOwnedRuntime for ProviderHostedControlTransport {
    async fn check_readiness(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        expected_boot: Option<&str>,
        status_request: Option<&crate::RuntimeStatusRequest>,
    ) -> crate::Result<()> {
        let captured = self.capture_desktop(handle).await?;
        if captured.identity.sandbox_id.as_deref() != Some(sandbox_id) {
            return Err(refused());
        }
        captured
            .readiness(self, expected_boot, status_request)
            .await
    }

    async fn challenge(&self, handle: &RuntimeHandle) -> crate::Result<DesktopOwnershipChallenge> {
        let started = Instant::now();
        let captured = bounded(
            started + Duration::from_secs(3),
            self.capture_desktop(handle),
        )
        .await?;
        let request = DesktopChallengeRequest {
            sandbox_id: captured.identity.sandbox_id.clone().ok_or_else(refused)?,
            runtime_id: handle.as_str().into(),
            previous: None,
        };
        let challenge: DesktopOwnershipChallenge = bounded(
            started + Duration::from_secs(3),
            captured.exchange(self, "challenge", &request),
        )
        .await?;
        let until = deadline(started, &challenge)?;
        let mut state = self.state.lock().await;
        state
            .desktop_challenges
            .retain(|_, pending| pending.deadline > Instant::now());
        if state.desktop_challenges.len() >= 128
            || state.desktop_challenges.contains_key(&challenge.nonce)
        {
            return Err(refused());
        }
        state.desktop_challenges.insert(
            challenge.nonce.clone(),
            Pending {
                captured,
                challenge: challenge.clone(),
                deadline: until,
            },
        );
        Ok(challenge)
    }

    async fn open(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        self.open_fenced(handle, owner, challenge)
            .await
            .map_err(|failure| failure.error)
    }

    async fn open_fenced(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> std::result::Result<crate::DesktopConnectionHandle, DesktopOpenError> {
        owner
            .validate()
            .map_err(|error| DesktopOpenError::released(error.into()))?;
        let pending = self
            .state
            .lock()
            .await
            .desktop_challenges
            .remove(&challenge.nonce)
            .ok_or_else(|| DesktopOpenError::released(refused()))?;
        if pending.challenge != *challenge
            || pending.captured.handle != *handle
            || owner.runtime_id != handle.as_str()
            || pending.captured.identity.sandbox_id.as_deref() != Some(&owner.sandbox_id)
        {
            return Err(DesktopOpenError::released(refused()));
        }
        if pending.deadline <= Instant::now() {
            return Err(DesktopOpenError::released(refused()));
        }
        // Recheck assignment/pod before sending confirm so pre-confirm refusal
        // is a definite no-effect outcome without wire ambiguity.
        bounded(pending.deadline, pending.captured.current(self))
            .await
            .map_err(DesktopOpenError::released)?;
        // Any failure once confirm starts is ambiguous (a lost ACK may have
        // installed ownership at the receiver) and must retain the durable claim.
        let control = bounded(pending.deadline, async {
            let request = DesktopConfirmation {
                ownership: owner.clone(),
                nonce: challenge.nonce.clone(),
            };
            diagnostics::observe("receiver_confirmation", async {
                let reply: DesktopAcknowledgement = observe(
                    "runtime_confirm",
                    pending.captured.exchange(self, "confirm", &request),
                )
                .await?;
                if reply.ownership != *owner {
                    return Err(refused());
                }
                Ok(())
            })
            .await?;
            Ok(Arc::new(control::Control::new(
                self.clone(),
                pending.captured.clone(),
                owner.clone(),
                pending.deadline,
            )))
        })
        .await
        .map_err(DesktopOpenError::uncertain)?;
        let opened = bounded(
            pending.deadline,
            observe(
                "runtime_handshake",
                pending.captured.connect(self, owner, control.clone()),
            ),
        )
        .await;
        match opened {
            Ok(connection) => Ok(connection),
            Err(error) => {
                // Handshake failed after confirm installed ownership. Revoke at
                // the captured receiver; only an acknowledged revoke permits
                // releasing the durable claim early.
                let revoked =
                    tokio::time::timeout(Duration::from_secs(2), control.revoke_ownership(owner))
                        .await;
                if matches!(revoked, Ok(Ok(()))) {
                    Err(DesktopOpenError::released(error))
                } else {
                    Err(DesktopOpenError::uncertain(error))
                }
            }
        }
    }
}

impl ProviderHostedControlTransport {
    async fn capture_desktop(&self, handle: &RuntimeHandle) -> crate::Result<Captured> {
        if matches!(self.client, RuntimeDiscovery::AgentSandbox(_))
            && self.native_transport == NativeRuntimeTransport::Direct
        {
            return Err(AdapterError::Unsupported(
                "owned desktop requires a fenced Kubernetes stream".into(),
            ));
        }
        let (identity, _) = self.native_endpoint_state(handle).await;
        if identity.sandbox_id.is_none() {
            return Err(refused());
        }
        let (endpoint, pod) = match &self.client {
            RuntimeDiscovery::Provider(_) => (self.endpoint(handle).await?, None),
            RuntimeDiscovery::AgentSandbox(client) => {
                if identity.request_sha256.is_none() {
                    return Err(refused());
                }
                let pod = client.pod_binding(handle).await?;
                if pod
                    .runtime_container_id
                    .as_deref()
                    .is_none_or(str::is_empty)
                    || pod.runtime_restart_count.is_none_or(|count| count < 0)
                {
                    return Err(refused());
                }
                let address = std::net::SocketAddr::new(pod.pod_ip, SUPERVISOR_PORT);
                let endpoint =
                    RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                        .with_control_token(client.control_token(&pod.sandbox_name))
                        .with_native_binding(handle.clone(), pod.clone())
                        .with_native_identity(identity.clone());
                (endpoint, Some(pod))
            }
        };
        let captured = Captured {
            handle: handle.clone(),
            endpoint,
            identity,
            pod,
        };
        captured.current(self).await?;
        Ok(captured)
    }
}

fn same_session(left: &DesktopOwnership, right: &DesktopOwnership) -> bool {
    left.sandbox_id == right.sandbox_id
        && left.runtime_id == right.runtime_id
        && left.boot_id == right.boot_id
        && left.session_id == right.session_id
        && left.epoch == right.epoch
}

fn deadline(started: Instant, challenge: &DesktopOwnershipChallenge) -> crate::Result<Instant> {
    challenge.validate()?;
    if challenge.valid_for_ms != DESKTOP_RECEIVER_LEASE_MS {
        return Err(refused());
    }
    let until = started + Duration::from_millis(challenge.valid_for_ms);
    if until <= Instant::now() {
        return Err(refused());
    }
    Ok(until)
}

async fn bounded<T>(
    until: Instant,
    operation: impl std::future::Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    if until <= Instant::now() {
        return Err(refused());
    }
    tokio::select! { biased;
        _ = tokio::time::sleep_until(until) => Err(refused()),
        result = operation => {
            if until <= Instant::now() { return Err(refused()); }
            result
        },
    }
}

fn refused() -> AdapterError {
    AdapterError::Unavailable("desktop receiver authority could not be established".into())
}

async fn observe<T>(
    phase: &'static str,
    operation: impl std::future::Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let started = tracing::enabled!(target: "cma::desktop::connect", tracing::Level::DEBUG)
        .then(Instant::now);
    let result = operation.await;
    if let Some(started) = started {
        // Scalar stages distinguish retained-floor confirmation from transport
        // setup without recording endpoint, credential or ownership identities.
        tracing::debug!(
            target: "cma::desktop::connect",
            phase,
            elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
            outcome = if result.is_ok() { "success" } else { "failure" },
            "desktop adapter phase completed"
        );
    }
    result
}

#[cfg(test)]
#[path = "provider_desktop_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "provider_desktop_legacy_tests.rs"]
mod legacy_tests;
