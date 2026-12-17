//! Optional exact finality for an owner-admitted whole-runtime retirement.
use crate::{AdapterError, Result, RuntimeAdoptionRequest, RuntimeProviderIncarnation};

/// A fresh observation of an original allocation name and all Pods owned by its UID.
/// Receipt-bound deletion has a separate acknowledgement contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAllocationAbsence {
    pub(crate) original: RuntimeProviderIncarnation,
    pub(crate) runtime_version: String,
    pub(crate) pods_version: String,
}

impl RuntimeAllocationAbsence {
    pub fn original(&self) -> &RuntimeProviderIncarnation {
        &self.original
    }

    pub fn observation_versions(&self) -> (&str, &str) {
        (&self.runtime_version, &self.pods_version)
    }
}

/// Provider identity of the receiver, excluding its address and credentials.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementPod {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_count: Option<i32>,
}

impl RetirementPod {
    pub(crate) fn by_uid(uid: String) -> Self {
        Self {
            uid,
            container_id: None,
            restart_count: None,
        }
    }

    pub fn is_uid_only(&self) -> bool {
        self.container_id.is_none() && self.restart_count.is_none()
    }
}

impl TryFrom<&crate::agent_sandbox::PodBinding> for RetirementPod {
    type Error = AdapterError;

    fn try_from(binding: &crate::agent_sandbox::PodBinding) -> Result<Self> {
        let Some(container_id) = &binding.runtime_container_id else {
            return Err(AdapterError::Unavailable(
                "retirement receiver has no container identity".into(),
            ));
        };
        let Some(restart_count) = binding.runtime_restart_count else {
            return Err(AdapterError::Unavailable(
                "retirement receiver has no container restart count".into(),
            ));
        };
        if binding.pod_uid.is_empty() || container_id.is_empty() || restart_count < 0 {
            return Err(AdapterError::Rejected(
                "retirement receiver identity is invalid".into(),
            ));
        }
        Ok(Self {
            uid: binding.pod_uid.clone(),
            container_id: Some(container_id.clone()),
            restart_count: Some(restart_count),
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RetirementReceiverProbe {
    Reachable(RetirementPod),
    Unreachable(RetirementPod),
    Inconclusive,
}

#[async_trait::async_trait]
pub trait RuntimeRetirement: Send + Sync {
    /// Observe a valid challenge or three consecutive failures on an unchanged owned Pod.
    /// This probe grants no authority to confirm or renew a runtime lease.
    async fn probe_retirement_receiver(
        &self,
        _request: &RuntimeAdoptionRequest,
        _owner: &crate::owner_protocol::TransportOwner,
    ) -> Result<RetirementReceiverProbe> {
        Ok(RetirementReceiverProbe::Inconclusive)
    }

    /// Repeat one ownership challenge without confirming or renewing it.
    /// A correlated failure for the exact native receiver returns true.
    async fn challenge_retirement_receiver(
        &self,
        request: &RuntimeAdoptionRequest,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> Result<bool>;

    /// Validate the original request/home, then perform ordinary fenced deletion.
    /// A missing control endpoint never proves that the original processes stopped.
    async fn retire_unreachable(
        &self,
        request: &RuntimeAdoptionRequest,
        receiver: &RetirementPod,
    ) -> Result<()>;

    /// Suspend the original runtime and prove no Pods retain its owner UID.
    async fn suspend_for_retirement(&self, request: &RuntimeAdoptionRequest) -> Result<()>;

    /// Delete the original runtime only after its suspended mode and Pod absence are proved.
    async fn retire_suspended(&self, request: &RuntimeAdoptionRequest) -> Result<()>;

    /// Fresh read-only proof that the original runtime, processes and claims are absent.
    /// Call after capturing the observation boundary, even after successful deletion.
    async fn verify_retired(&self, request: &RuntimeAdoptionRequest) -> Result<()>;

    /// Evict idle local transport sessions (for example pooled Kubernetes exec streams)
    /// for `handle` without deleting the remote runtime or mutating its binding state.
    async fn release_idle_transport(&self, _handle: &crate::RuntimeHandle) {}
}
