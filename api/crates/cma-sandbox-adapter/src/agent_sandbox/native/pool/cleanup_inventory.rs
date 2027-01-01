//! Native provider bindings for cleanup observations.

use crate::cleanup_inventory_policy::member_pod_absence_proved;
use crate::native_cleanup_inventory::{
    self, CleanupInventoryError, CleanupMembersError, RetainedClaim, RetainedHome,
};
use kube::{api::DynamicObject, ResourceExt};

use super::HomeVolumeAttachment;

use super::{
    api_error, rejected, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolHomeOrigin,
    NativePoolMember, Result,
};

impl AgentSandboxPools {
    // formal: core — Accept only a returned version from the original Pod absence read. | agent_sandbox::pool::cleanup_inventory_policy::member_pod_absence_proved
    pub(in crate::agent_sandbox::native) async fn prove_member_pods_absent(
        &self,
        name: &str,
        uid: &str,
    ) -> Result<()> {
        let version = self.member_pod_absence_version(name, uid).await?;
        if member_pod_absence_proved(version.as_deref()) {
            Ok(())
        } else {
            Err(unavailable("native member Pods remain present"))
        }
    }

    // formal: no decision — Pass the original member identity through the Pod read without a captured Pod UID.
    pub(in crate::agent_sandbox::native) async fn member_pod_absence_version(
        &self,
        name: &str,
        uid: &str,
    ) -> Result<Option<String>> {
        self.pod_absence_version(name, uid, None).await
    }

    // formal: core — Send the original namespace, member identity and optional captured Pod UID to the inventory read, then map its original error. | agent_sandbox::pool::cleanup_inventory_policy::cleanup_pod_present
    pub(in crate::agent_sandbox::native) async fn pod_absence_version(
        &self,
        name: &str,
        member_uid: &str,
        captured_uid: Option<&str>,
    ) -> Result<Option<String>> {
        native_cleanup_inventory::pod_absence_version(
            &self.pods,
            &self.config.namespace,
            name,
            member_uid,
            captured_uid,
        )
        .await
        .map_err(cleanup_error)
    }

    // formal: core — Send the original namespace, member identity and predecessor UID to the named successor read. | agent_sandbox::pool::cleanup_inventory_policy::cleanup_successor
    pub(in crate::agent_sandbox::native) async fn member_successor_pod(
        &self,
        name: &str,
        member_uid: &str,
        predecessor_uid: &str,
    ) -> Result<k8s_openapi::api::core::v1::Pod> {
        native_cleanup_inventory::member_successor_pod(
            &self.pods,
            &self.config.namespace,
            name,
            member_uid,
            predecessor_uid,
        )
        .await
        .map_err(cleanup_error)
    }

    // formal: core — Read the retirement volumes with the same member identity, retained Home name and generation, and observed native policy. | agent_sandbox::pool::cleanup_inventory_policy::cleanup_retirement_volume
    pub(in crate::agent_sandbox::native) async fn prove_retirement_volumes_absent(
        &self,
        member_name: &str,
        member_uid: &str,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        native_cleanup_inventory::prove_retirement_volumes_absent(
            &self.volumes,
            &self.config.namespace,
            member_name,
            member_uid,
            RetainedHome {
                name: &home.receipt.storage_reference,
                uid: &home.receipt.storage_generation,
                native: home.request.policy.is_native_vct(),
            },
        )
        .await
        .map_err(cleanup_error)
    }

    // formal: core — Qualify the original observed member against the projected Claim and the configured namespace. | agent_sandbox::pool::cleanup_inventory_policy::cleanup_member_identity
    pub(super) fn cleanup_member(
        &self,
        member: &DynamicObject,
        claim: &NativePoolClaim,
    ) -> Result<()> {
        native_cleanup_inventory::cleanup_member(
            &self.config.namespace,
            member,
            &retained_claim(claim),
        )
        .map_err(cleanup_error)
    }

    // formal: blocked — Validate each named volume against its original owned Claim, member and PVC before returning the observed cleanup members. | Kubernetes DynamicObject, retained volume validator and typed provider errors | The qualified inventory supplies each member and its PVC UID to the original validator and returns its error unchanged. | agent_sandbox::native::pool::cleanup_tests::unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc
    pub(super) async fn cleanup_members(
        &self,
        claim: &NativePoolClaim,
    ) -> Result<Vec<NativePoolMember>> {
        native_cleanup_inventory::cleanup_members(
            &self.members,
            &self.volumes,
            &self.config.namespace,
            retained_claim(claim),
            |member, volume, pvc_uid| {
                let mut assigned = claim.clone();
                assigned.sandbox_name = Some(member.name_any());
                let origin = NativePoolHomeOrigin {
                    claim: assigned,
                    sandbox_uid: member.uid().unwrap(),
                    pvc_uid: pvc_uid.into(),
                };
                self.validate_native_volume(volume, &origin)
            },
        )
        .await
        .map(|members| {
            members
                .into_iter()
                .map(|member| NativePoolMember::new(member.name, member.uid, member.pvc_uid))
                .collect()
        })
        .map_err(|error| match error {
            CleanupMembersError::Inventory(error) => cleanup_error(error),
            CleanupMembersError::Volume(error) => error,
        })
    }
}

// formal: no decision — Project the original Claim, optional member name and Home policy kind.
fn retained_claim(claim: &NativePoolClaim) -> RetainedClaim<'_> {
    RetainedClaim {
        name: &claim.name,
        uid: &claim.uid,
        sandbox_name: claim.sandbox_name.as_deref(),
        native_home: claim.request.home.policy.is_native_vct(),
    }
}

// formal: blocked — Carry each received inventory error through its original conversion. | Opaque Kubernetes error and inventory error variants | Preserve provider, page, rejection and unavailability distinctions and their original details. | agent_sandbox::native::pool::sandbox_census::tests::cleanup_error_preserves_all_inventory_error_routes
pub(super) fn cleanup_error(error: CleanupInventoryError) -> cma_sandbox_contract::error::AdapterError {
    match error {
        CleanupInventoryError::Provider(error) => api_error(error),
        CleanupInventoryError::Page(error) => super::claim_inventory::page_error(error),
        CleanupInventoryError::Rejected(message) => rejected(message),
        CleanupInventoryError::Unavailable(message) => unavailable(message),
    }
}
