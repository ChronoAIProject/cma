//! Confirms provider objects are gone after an aborted warm-pool claim, using direct GETs
//! with Foreground DELETE of the SandboxClaim so Kubernetes GC collects owned Sandboxes.
//!
//! Checkpoints Claim UID, assigned Sandbox name/UID, and PVC UID BEFORE issuing
//! any Foreground DELETE, validates every ownerReference UID before deleting or
//! certifying absence, and requires absence of Claim, original Sandbox, Pod, and PVC.
use cma_sandbox_adapter::{
    native_v2_cleanup::{
        retirement_ownership, AbortedClaimError, NativeV2Cleanup, RetirementOwnership,
    },
    retiring_pod::RetiringPodError,
};
#[cfg(test)]
use kube::api::DeleteParams;
use kube::api::DynamicObject;

use super::v2_claim::{AbortedClaimAbsence, AbortedClaimCheckpoint};
use super::{api_error, rejected, unavailable, AgentSandboxPools, Result};
use crate::AdapterError;

impl AgentSandboxPools {
    /// Confirm the live definition matches the recorded retirement identity.
    // formal: blocked — Map provider retirement ownership to the original typed Layer 3 error. | Kubernetes metadata and provider identity variants | Preserve deployment refusal before UID and definition refusal. | agent_sandbox::pool::v2_cleanup::tests::retirement_ownership_keeps_all_typed_results
    pub(super) fn verify_retirement_ownership(
        &self,
        obj: &DynamicObject,
        expected_uid: Option<&str>,
        expected_kind: &str,
        config_sha256: &str,
    ) -> Result<()> {
        match retirement_ownership(
            obj,
            &self.config.namespace,
            &self.config.deployment,
            expected_uid,
            expected_kind,
            config_sha256,
        ) {
            RetirementOwnership::Original => Ok(()),
            RetirementOwnership::Foreign => Err(rejected(
                "warm pool retirement refused: object not owned by this deployment",
            )),
            RetirementOwnership::UidChanged => Err(AdapterError::NativePoolBindingUidMismatch),
            RetirementOwnership::DefinitionChanged => Err(rejected(
                "warm pool retirement refused: definition kind or config digest does not match",
            )),
        }
    }

    /// Checkpoint original aborted allocation identities and prove provider absence.
    // formal: blocked — Supply the original native resource clients and preserve the typed cleanup response. | Layer 3 provider config and error conversion | Pass the exact namespace, deployment, retained key and checkpoint. | v2_claim_tests::cleanup_checkpoints_cold_member_before_assignment_and_deletes_unowned_pvc_by_uid
    pub async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        recorded: &AbortedClaimCheckpoint,
    ) -> Result<AbortedClaimAbsence> {
        NativeV2Cleanup {
            claims: &self.claims,
            members: &self.members,
            pods: &self.pods,
            volumes: &self.volumes,
            namespace: &self.config.namespace,
            deployment: &self.config.deployment,
        }
        .delete_aborted_claim_and_confirm_absent(claim_name, expected_claim_key, recorded)
        .await
        .map_err(aborted_claim_error)
    }
}

// formal: blocked — Carry the original provider or cleanup failure to Layer 3. | Kubernetes and Layer 3 error types | Preserve provider classification, original rejection and retry text, and the retiring-object error. | agent_sandbox::pool::v2_cleanup::tests::aborted_cleanup_keeps_all_typed_errors
fn aborted_claim_error(error: AbortedClaimError) -> AdapterError {
    match error {
        AbortedClaimError::Provider(error) => api_error(error),
        AbortedClaimError::Rejected(message) => rejected(&message),
        AbortedClaimError::Unavailable(message) => unavailable(message),
        AbortedClaimError::RetiringPod(error) => retiring_pod_error(error),
    }
}

// formal: blocked — Project the same UID and resourceVersion into foreground provider preconditions. | Kubernetes metadata and typed Layer 3 errors | Forward the existing RetiringPod checks and their exact errors. | agent_sandbox::pool::v2_cleanup::tests::fenced_cleanup_keeps_the_four_typed_retirement_errors
#[cfg(test)]
pub(super) fn foreground_delete_params(obj: &DynamicObject) -> Result<DeleteParams> {
    cma_sandbox_adapter::retiring_pod::foreground_delete_params(obj).map_err(retiring_pod_error)
}

// formal: blocked — Preserve all four original retirement provider error routes. | Kubernetes and Layer 3 error variants | Keep the original missing UID, version, changed and provider dispositions. | agent_sandbox::pool::v2_cleanup::tests::fenced_cleanup_keeps_the_four_typed_retirement_errors
pub(super) fn retiring_pod_error(error: RetiringPodError) -> AdapterError {
    match error {
        RetiringPodError::MissingUid => rejected("Kubernetes object UID missing for fenced delete"),
        RetiringPodError::MissingResourceVersion => {
            rejected("Kubernetes object resourceVersion missing for fenced delete")
        }
        RetiringPodError::Changed => unavailable("retiring Pod changed before deletion"),
        RetiringPodError::Kubernetes(error) => api_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retirement_ownership_keeps_all_typed_results() {
        let fixture = super::super::fixture::Fixture::new().await;
        let mut observed: DynamicObject = serde_json::from_value(serde_json::json!({
            "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxWarmPool",
            "metadata":{"name":"pool","namespace":"foreign","uid":"other",
                "labels":{"cma/control-plane":fixture.client.config.deployment},
                "annotations":{"cma/native-pool-config":"wrong"}}
        }))
        .unwrap();
        let check = |observed: &DynamicObject| {
            fixture.client.verify_retirement_ownership(
                observed,
                Some("uid"),
                "SandboxWarmPool",
                "expected",
            )
        };
        assert!(
            matches!(check(&observed), Err(AdapterError::Rejected(message))
            if message == "warm pool retirement refused: object not owned by this deployment")
        );
        observed.metadata.namespace = Some(fixture.client.config.namespace.clone());
        assert!(matches!(
            check(&observed),
            Err(AdapterError::NativePoolBindingUidMismatch)
        ));
        observed.metadata.uid = Some("uid".into());
        assert!(
            matches!(check(&observed), Err(AdapterError::Rejected(message))
            if message == "warm pool retirement refused: definition kind or config digest does not match")
        );
        observed
            .metadata
            .annotations
            .as_mut()
            .unwrap()
            .insert("cma/native-pool-config".into(), "expected".into());
        assert!(check(&observed).is_ok());
    }

    #[test]
    fn aborted_cleanup_keeps_all_typed_errors() {
        let provider = kube::Error::Api(Box::new(
            kube::core::Status::failure("fixture", "Forbidden").with_code(403),
        ));
        assert!(
            matches!(aborted_claim_error(AbortedClaimError::Provider(provider)),
            AdapterError::Rejected(message) if message == "Kubernetes rejected Sandbox operation (403)")
        );
        assert!(
            matches!(aborted_claim_error(AbortedClaimError::Rejected("identity changed".into())),
            AdapterError::Rejected(message) if message == "identity changed")
        );
        assert!(matches!(aborted_claim_error(AbortedClaimError::Unavailable(
            "Kubernetes precondition failed deleting aborted claim; retry"
        )), AdapterError::Unavailable(message) if message == "Kubernetes precondition failed deleting aborted claim; retry"));
        assert!(
            matches!(aborted_claim_error(AbortedClaimError::RetiringPod(RetiringPodError::MissingUid)),
            AdapterError::Rejected(message) if message == "Kubernetes object UID missing for fenced delete")
        );
    }

    #[test]
    fn fenced_cleanup_keeps_the_four_typed_retirement_errors() {
        let mut object: DynamicObject = serde_json::from_value(serde_json::json!({
            "apiVersion":"agents.x-k8s.io/v1beta1",
            "kind":"Sandbox",
            "metadata":{"name":"member"}
        }))
        .unwrap();
        assert!(matches!(
            foreground_delete_params(&object),
            Err(AdapterError::Rejected(message))
                if message == "Kubernetes object UID missing for fenced delete"
        ));
        object.metadata.uid = Some("uid".into());
        assert!(matches!(
            foreground_delete_params(&object),
            Err(AdapterError::Rejected(message))
                if message == "Kubernetes object resourceVersion missing for fenced delete"
        ));
        object.metadata.resource_version = Some("7".into());
        let params = foreground_delete_params(&object).unwrap();
        let expected = params.preconditions.unwrap();
        assert_eq!(expected.uid.as_deref(), Some("uid"));
        assert_eq!(expected.resource_version.as_deref(), Some("7"));
        assert!(matches!(
            retiring_pod_error(RetiringPodError::Changed),
            AdapterError::Unavailable(message) if message == "retiring Pod changed before deletion"
        ));
        let error = kube::Error::Api(Box::new(
            kube::core::Status::failure("fixture", "ServiceUnavailable").with_code(503),
        ));
        assert!(matches!(
            retiring_pod_error(RetiringPodError::Kubernetes(error)),
            AdapterError::Unavailable(message) if message == "Kubernetes Sandbox operation failed"
        ));
    }
}
