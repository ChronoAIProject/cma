//! Layer 3 bindings for native cleanup observations.

use cma_sandbox_adapter::native_cleanup_inventory::{
    self, CleanupInventoryError, CleanupMembersError, RetainedClaim, RetainedHome,
};
use kube::{api::DynamicObject, Api, ResourceExt};

use crate::HomeVolumeAttachment;

use super::{
    api_error, rejected, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolHomeOrigin,
    NativePoolMember, Result,
};

impl AgentSandboxPools {
    pub(in crate::agent_sandbox) async fn prove_member_pods_absent(
        &self,
        name: &str,
        uid: &str,
    ) -> Result<()> {
        self.member_pod_absence_version(name, uid)
            .await?
            .map(|_| ())
            .ok_or_else(|| unavailable("native member Pods remain present"))
    }

    pub(in crate::agent_sandbox) async fn member_pod_absence_version(
        &self,
        name: &str,
        uid: &str,
    ) -> Result<Option<String>> {
        self.pod_absence_version(name, uid, None).await
    }

    pub(in crate::agent_sandbox) async fn pod_absence_version(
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

    pub(in crate::agent_sandbox) async fn member_successor_pod(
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

    pub(in crate::agent_sandbox) async fn prove_retirement_volumes_absent(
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

fn retained_claim(claim: &NativePoolClaim) -> RetainedClaim<'_> {
    RetainedClaim {
        name: &claim.name,
        uid: &claim.uid,
        sandbox_name: claim.sandbox_name.as_deref(),
        native_home: claim.request.home.policy.is_native_vct(),
    }
}

pub(super) fn cleanup_error(error: CleanupInventoryError) -> crate::AdapterError {
    match error {
        CleanupInventoryError::Provider(error) => api_error(error),
        CleanupInventoryError::Page(error) => super::claim_inventory::page_error(error),
        CleanupInventoryError::Rejected(message) => rejected(message),
        CleanupInventoryError::Unavailable(message) => unavailable(message),
    }
}

pub(super) async fn complete<K>(api: &Api<K>) -> Result<Vec<K>>
where
    K: Clone + std::fmt::Debug + serde::de::DeserializeOwned + kube::Resource,
{
    native_cleanup_inventory::complete(api)
        .await
        .map_err(cleanup_error)
}
