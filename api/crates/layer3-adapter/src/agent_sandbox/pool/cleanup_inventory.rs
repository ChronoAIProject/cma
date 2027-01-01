use std::collections::BTreeSet;

use cma_sandbox_adapter::{
    cleanup_member_owned, direct_pod_absence_version, direct_pod_disposition,
    inventory_identity_count_allowed, inventory_page_progress, inventory_page_token,
    inventory_page_version, DirectPodDisposition,
    NativeOwnerReference, ObservedCleanupMember, DIRECT_POD_ABSENCE_FALLBACK,
};
use kube::{
    api::{DynamicObject, ListParams},
    Api, ResourceExt,
};

use crate::HomeVolumeAttachment;

use super::{
    api_error, association::owners, rejected, unavailable, AgentSandboxPools, NativePoolClaim,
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

    /// Observe exact Pod absence by direct GET without issuing any Pod LIST.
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
        let Some(pod) = self.pods.get_opt(name).await.map_err(api_error)? else {
            return Ok(Some(DIRECT_POD_ABSENCE_FALLBACK.into()));
        };
        let owner_uids: Vec<_> = owners(&pod)
            .iter()
            .map(|owner| owner.uid.as_str())
            .collect();
        match direct_pod_disposition(
            pod.metadata.namespace.as_deref(),
            &self.config.namespace,
            pod.metadata.uid.as_deref(),
            captured_uid,
            &owner_uids,
            member_uid,
        ) {
            DirectPodDisposition::OutsideNamespace => {
                Err(rejected("native Pod is outside its namespace"))
            }
            DirectPodDisposition::Captured | DirectPodDisposition::MemberOwned => Ok(None),
            DirectPodDisposition::Unrelated => Ok(Some(
                direct_pod_absence_version(pod.metadata.resource_version.as_deref()).to_owned(),
            )),
        }
    }

    pub(in crate::agent_sandbox) async fn member_successor_pod(
        &self,
        name: &str,
        member_uid: &str,
        predecessor_uid: &str,
    ) -> Result<k8s_openapi::api::core::v1::Pod> {
        let Some(pod) = self.pods.get_opt(name).await.map_err(api_error)? else {
            return Err(unavailable("Revive successor Pod is absent"));
        };
        let owner_uids: Vec<_> = owners(&pod)
            .iter()
            .map(|owner| owner.uid.as_str())
            .collect();
        match direct_pod_disposition(
            pod.metadata.namespace.as_deref(),
            &self.config.namespace,
            pod.metadata.uid.as_deref(),
            Some(predecessor_uid),
            &owner_uids,
            member_uid,
        ) {
            DirectPodDisposition::OutsideNamespace => {
                Err(rejected("native Pod is outside its namespace"))
            }
            DirectPodDisposition::Captured => {
                Err(unavailable("Revive predecessor Pod remains present"))
            }
            DirectPodDisposition::Unrelated => Err(unavailable("Revive successor Pod is absent")),
            DirectPodDisposition::MemberOwned => pod
                .try_parse()
                .map_err(|_| rejected("Revive successor Pod is invalid")),
        }
    }

    pub(in crate::agent_sandbox) async fn prove_retirement_volumes_absent(
        &self,
        member_name: &str,
        member_uid: &str,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        let mut candidates = BTreeSet::new();
        candidates.insert(home.receipt.storage_reference.clone());
        candidates.insert(format!("home-{member_name}"));
        for pvc_name in candidates {
            let Some(volume) = self.volumes.get_opt(&pvc_name).await.map_err(api_error)? else {
                continue;
            };
            if volume.namespace().as_deref() != Some(&self.config.namespace) {
                return Err(rejected("retirement PVC is outside its namespace"));
            }
            let original_home =
                volume.metadata.uid.as_deref() == Some(home.receipt.storage_generation.as_str());
            if volume.metadata.name.as_deref() == Some(home.receipt.storage_reference.as_str())
                && !original_home
            {
                return Err(rejected("retirement home UID changed"));
            }
            // A native VCT still belongs to this retirement if its owner
            // reference was removed. Detached legacy homes release later.
            let present = (original_home && home.request.policy.is_native_vct())
                || volume
                    .metadata
                    .owner_references
                    .iter()
                    .flatten()
                    .any(|owner| owner.uid == member_uid);
            if present {
                return Err(unavailable("native retirement PVCs remain present"));
            }
        }
        Ok(())
    }

    pub(super) fn cleanup_member(
        &self,
        member: &DynamicObject,
        claim: &NativePoolClaim,
    ) -> Result<()> {
        let observed_owners: Vec<_> = owners(member)
            .iter()
            .map(|owner| NativeOwnerReference {
                api_version: &owner.api_version,
                kind: &owner.kind,
                uid: &owner.uid,
                name: &owner.name,
                controller: owner.controller,
            })
            .collect();
        let observed = ObservedCleanupMember {
            namespace: member.metadata.namespace.as_deref(),
            resource: member
                .types
                .as_ref()
                .map(|kind| (kind.api_version.as_str(), kind.kind.as_str())),
            name: &member.name_any(),
            uid: member.metadata.uid.as_deref(),
            resource_version: member.metadata.resource_version.as_deref(),
            owners: &observed_owners,
        };
        if !cleanup_member_owned(observed, &self.config.namespace, &claim.name, &claim.uid) {
            return Err(rejected("native cleanup member has another owner"));
        }
        Ok(())
    }

    pub(super) async fn cleanup_members(
        &self,
        claim: &NativePoolClaim,
    ) -> Result<Vec<NativePoolMember>> {
        let candidates: BTreeSet<&str> = std::iter::once(claim.name.as_str())
            .chain(claim.sandbox_name.as_deref())
            .collect();
        let mut owned = Vec::new();
        for candidate in candidates {
            let Some(member) = self.members.get_opt(candidate).await.map_err(api_error)? else {
                continue;
            };
            self.cleanup_member(&member, claim)?;
            let pvc_uid = if claim.request.home.policy.is_native_vct() {
                let volume = self
                    .volumes
                    .get_opt(&format!("home-{}", member.name_any()))
                    .await
                    .map_err(api_error)?;
                if let Some(volume) = volume {
                    let uid = volume
                        .uid()
                        .ok_or_else(|| rejected("native cleanup PVC UID missing"))?;
                    let mut assigned = claim.clone();
                    assigned.sandbox_name = Some(member.name_any());
                    let origin = super::NativePoolHomeOrigin {
                        claim: assigned,
                        sandbox_uid: member.uid().unwrap(),
                        pvc_uid: uid.clone(),
                    };
                    let mut observed = volume;
                    observed.metadata.deletion_timestamp = None;
                    self.validate_native_volume(&observed, &origin)?;
                    Some(uid)
                } else {
                    None
                }
            } else {
                None
            };
            owned.push(NativePoolMember {
                name: member.name_any(),
                uid: member.uid().unwrap(),
                pvc_uid,
            });
        }
        Ok(owned)
    }
}

pub(super) async fn complete<K>(api: &Api<K>) -> Result<Vec<K>>
where
    K: Clone + std::fmt::Debug + serde::de::DeserializeOwned + kube::Resource,
{
    complete_with_version(api).await.map(|(objects, _)| objects)
}

async fn complete_with_version<K>(api: &Api<K>) -> Result<(Vec<K>, String)>
where
    K: Clone + std::fmt::Debug + serde::de::DeserializeOwned + kube::Resource,
{
    let mut cursor = PageCursor::default();
    let mut objects = Vec::new();
    loop {
        let page = api.list(&cursor.params()).await.map_err(api_error)?;
        let complete = cursor.accept(&page)?;
        objects.extend(page.items);
        if complete {
            let version = cursor
                .version
                .ok_or_else(|| unavailable("native cleanup inventory has no version"))?;
            return Ok((objects, version));
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct PageCursor {
    cursor: Option<String>,
    cursors: Vec<String>,
    identities: BTreeSet<String>,
    version: Option<String>,
    pages: usize,
}

impl PageCursor {
    pub(super) fn params(&self) -> ListParams {
        let params = ListParams::default().limit(200);
        self.cursor
            .as_ref()
            .map_or(params.clone(), |cursor| params.continue_token(cursor))
    }

    pub(super) fn accept<K>(&mut self, page: &kube::api::ObjectList<K>) -> Result<bool>
    where
        K: kube::Resource + Clone,
    {
        // Validate on a temporary checkpoint so an invalid later page cannot
        // partially advance identity, continuation or snapshot authority.
        let mut next = self.clone();
        let observed = inventory_page_version(
            next.version.as_deref(),
            page.metadata.resource_version.as_deref(),
        )
        .map_err(|reason| unavailable(reason.message()))?;
        next.version = Some(observed.to_owned());
        for object in &page.items {
            if !next.identities.insert(
                object
                    .uid()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| rejected("native cleanup object has no UID"))?,
            ) {
                return Err(rejected("native cleanup inventory repeats an identity"));
            }
            if !inventory_identity_count_allowed(next.identities.len()) {
                return Err(unavailable("native cleanup inventory exceeds its bound"));
            }
        }
        next.pages += 1;
        let cursor = inventory_page_token(page.metadata.continue_.as_deref())
            .map_err(|reason| unavailable(reason.message()))?;
        if let Some(cursor) = cursor {
            inventory_page_progress(&next.cursors, cursor, next.pages)
                .map_err(|reason| unavailable(reason.message()))?;
            next.cursors.push(cursor.to_owned());
        }
        let complete = cursor.is_none();
        next.cursor = cursor.map(str::to_owned);
        *self = next;
        Ok(complete)
    }
}
