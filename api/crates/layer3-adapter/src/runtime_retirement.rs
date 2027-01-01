//! Optional exact finality for an owner-admitted whole-runtime retirement.
use crate::{Result, RuntimeAdoptionRequest};

pub use cma_sandbox_contract::runtime_retirement::{
    RetirementPod, RetirementReceiverProbe, RuntimeAllocationAbsence,
};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agent_sandbox::PodBinding, AdapterError};

    #[test]
    fn retirement_pod_preserves_original_binding_and_refusal_order() {
        let mut binding = PodBinding {
            sandbox_name: "sandbox-fixture".into(),
            sandbox_uid: "sandbox-uid".into(),
            pod_name: "pod-fixture".into(),
            pod_uid: "pod-uid".into(),
            pod_ip: "192.0.2.8".parse().unwrap(),
            runtime_generation: Some(45),
            runtime_container_id: None,
            runtime_restart_count: None,
        };
        assert_eq!(
            RetirementPod::try_from(&binding).map_err(AdapterError::from),
            Err(AdapterError::Unavailable(
                "retirement receiver has no container identity".into(),
            )),
        );

        binding.runtime_container_id = Some("container-fixture".into());
        assert_eq!(
            RetirementPod::try_from(&binding).map_err(AdapterError::from),
            Err(AdapterError::Unavailable(
                "retirement receiver has no container restart count".into(),
            )),
        );

        binding.runtime_restart_count = Some(-1);
        assert_eq!(
            RetirementPod::try_from(&binding).map_err(AdapterError::from),
            Err(AdapterError::Rejected(
                "retirement receiver identity is invalid".into(),
            )),
        );

        binding.runtime_restart_count = Some(3);
        assert_eq!(
            RetirementPod::try_from(&binding).map_err(AdapterError::from),
            Ok(RetirementPod {
                uid: "pod-uid".into(),
                container_id: Some("container-fixture".into()),
                restart_count: Some(3),
            }),
        );
    }
}
