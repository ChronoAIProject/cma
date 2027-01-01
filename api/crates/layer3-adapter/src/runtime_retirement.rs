//! Optional exact finality for an owner-admitted whole-runtime retirement.

pub use cma_sandbox_contract::runtime_retirement::{
    RetirementPod, RetirementReceiverProbe, RuntimeAllocationAbsence,
};

pub use cma_sandbox_contract::runtime_retirement::RuntimeRetirement;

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
