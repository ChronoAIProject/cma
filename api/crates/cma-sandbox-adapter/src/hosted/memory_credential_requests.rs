//! Record credential requests after the in-memory receiver is verified.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_credential_requests_binding {
    () => {
use std::sync::Mutex;

use super::mutations::{credential_identity, MutationPayload};
use super::state::fingerprint;
use super::InMemoryHostedBackend;
use crate::owner_protocol::SandboxTransportOwner;
use crate::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, RotateCredentialPayload,
    RotateCredentialRequest,
};
use crate::RuntimeHandle;

#[derive(Default)]
pub(super) struct CredentialRequests {
    bootstrap: Mutex<Vec<(RuntimeHandle, BootstrapRuntimeRequest)>>,
    bootstrap_owners: Mutex<Vec<SandboxTransportOwner>>,
    rotations: Mutex<Vec<(RuntimeHandle, RotateCredentialRequest)>>,
}

impl MutationPayload for BootstrapRuntimePayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        fingerprint(&(
            &self.rt_op_id,
            credential_identity(&self.credential),
            &self.install,
            &self.default_workspace,
        ))
    }

    fn observe_credential_request(
        observations: &CredentialRequests,
        handle: &RuntimeHandle,
        request: &BootstrapRuntimeRequest,
        owner: Option<&SandboxTransportOwner>,
    ) {
        let mut bootstrap = observations.bootstrap.lock().unwrap();
        bootstrap.push((handle.clone(), request.clone()));
        if let Some(owner) = owner {
            observations
                .bootstrap_owners
                .lock()
                .unwrap()
                .push(owner.clone());
        }
    }
}

impl MutationPayload for RotateCredentialPayload {
    fn rt_op_id(&self) -> &str {
        &self.rt_op_id
    }

    fn fingerprint(&self) -> crate::Result<String> {
        fingerprint(&(&self.rt_op_id, credential_identity(&self.credential)))
    }

    fn observe_credential_request(
        observations: &CredentialRequests,
        handle: &RuntimeHandle,
        request: &RotateCredentialRequest,
        _owner: Option<&SandboxTransportOwner>,
    ) {
        observations
            .rotations
            .lock()
            .unwrap()
            .push((handle.clone(), request.clone()));
    }
}

impl InMemoryHostedBackend {
    /// Record subsequent bootstrap and rotation requests for fixture assertions.
    /// Request values contain credentials and should only be recorded in tests.
    #[doc(hidden)]
    pub fn record_credential_requests(&self) {
        self.credential_requests
            .get_or_init(CredentialRequests::default);
    }

    #[doc(hidden)]
    pub fn bootstrap_requests(&self) -> Vec<(RuntimeHandle, BootstrapRuntimeRequest)> {
        self.credential_requests
            .get()
            .map(|requests| requests.bootstrap.lock().unwrap().clone())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn bootstrap_sandbox_owners(&self) -> Vec<SandboxTransportOwner> {
        self.credential_requests
            .get()
            .map(|requests| requests.bootstrap_owners.lock().unwrap().clone())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn rotate_credential_requests(&self) -> Vec<(RuntimeHandle, RotateCredentialRequest)> {
        self.credential_requests
            .get()
            .map(|requests| requests.rotations.lock().unwrap().clone())
            .unwrap_or_default()
    }
}
    };
}
