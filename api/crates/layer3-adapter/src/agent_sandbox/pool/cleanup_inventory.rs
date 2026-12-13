use std::collections::BTreeSet;

use kube::{
    api::{DynamicObject, ListParams},
    Api, ResourceExt,
};

use crate::HomeVolumeAttachment;

use super::{
    api_error,
    association::{associated, owners, warm_pool_label_matches, CLAIM_UID_LABEL},
    cleanup::CleanupObservation,
    model, rejected, unavailable, AgentSandboxPools, NativePoolClaim, NativePoolCleanup,
    NativePoolMember, Result, API_VERSION,
};

use super::super::pods;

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
            return Ok(Some("absent-get".into()));
        };
        if pod.namespace().as_deref() != Some(&self.config.namespace) {
            return Err(rejected("native Pod is outside its namespace"));
        }
        let present = captured_uid.is_some_and(|uid| pod.metadata.uid.as_deref() == Some(uid))
            || owners(&pod).iter().any(|owner| owner.uid == member_uid);
        if present {
            return Ok(None);
        }
        Ok(Some(
            pod.resource_version()
                .filter(|v| !v.is_empty() && v != "0")
                .unwrap_or_else(|| "absent-get".into()),
        ))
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
        if pod.namespace().as_deref() != Some(&self.config.namespace) {
            return Err(rejected("native Pod is outside its namespace"));
        }
        if pod.metadata.uid.as_deref() == Some(predecessor_uid) {
            return Err(unavailable("Revive predecessor Pod remains present"));
        }
        if !owners(&pod).iter().any(|owner| owner.uid == member_uid) {
            return Err(unavailable("Revive successor Pod is absent"));
        }
        pod.try_parse()
            .map_err(|_| rejected("Revive successor Pod is invalid"))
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
        let owners = member
            .metadata
            .owner_references
            .as_deref()
            .unwrap_or_default();
        if member.namespace().as_deref() != Some(&self.config.namespace)
            || member.types.as_ref().is_none_or(|kind| {
                kind.api_version != "agents.x-k8s.io/v1beta1" || kind.kind != "Sandbox"
            })
            || member
                .uid()
                .as_deref()
                .is_none_or(|uid| !super::super::model::dns_label(uid))
            || member
                .resource_version()
                .as_deref()
                .is_none_or(str::is_empty)
            || !super::super::model::dns_label(&member.name_any())
            || owners.len() != 1
            || !owners.iter().all(|owner| {
                owner.api_version == API_VERSION
                    && owner.kind == "SandboxClaim"
                    && owner.uid == claim.uid
                    && owner.name == claim.name
                    && owner.controller == Some(true)
            })
        {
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

    pub(super) async fn observe_cleanup_pods(
        &self,
        original: &NativePoolCleanup,
    ) -> Result<CleanupObservation> {
        let claim_name = match &original.claim {
            Some(claim) => claim.name.clone(),
            // Cold members take the Claim name, even if the Claim disappeared
            // before we received or persisted its UID.
            None => model::claim(&self.config, &original.request)?.name_any(),
        };
        let claim_uid = original.claim.as_ref().map(|claim| claim.uid.as_str());
        let member_names: BTreeSet<_> = std::iter::once(claim_name.as_str())
            .chain(
                original
                    .claim
                    .iter()
                    .filter_map(|c| c.sandbox_name.as_deref()),
            )
            .chain(original.members.iter().map(|m| m.name.as_str()))
            .collect();
        let tracking_hashes: BTreeSet<_> = member_names
            .iter()
            .map(|name| pods::name_hash(name))
            .collect();
        // A named Pod (including a replacement) still blocks this cleanup.
        for name in &member_names {
            if self.pods.get_opt(name).await.map_err(api_error)?.is_some() {
                return Ok(CleanupObservation::Pending(
                    "native member Pods remain present",
                ));
            }
        }
        // With no recorded Claim there is no owner UID to look up. This
        // includes a definitive refusal of the original Claim POST.
        if original.claim.is_none() {
            return Ok(CleanupObservation::Absent {
                pod_list_version: "absent-get".into(),
            });
        }
        let snapshot = self.cleanup_pod_metadata(&claim_name).await?;
        for pod in snapshot.pods.values() {
            let pod_name = pod.name_any();
            let pod_claim_uid = pod.labels().get(CLAIM_UID_LABEL).map(String::as_str);
            let tracking = pod.labels().get(pods::TRACKING_LABEL);
            let pod_owners = owners(pod);
            if member_names.contains(pod_name.as_str())
                || tracking.is_some_and(|label| tracking_hashes.contains(label))
                || claim_uid.is_some_and(|uid| pod_claim_uid == Some(uid))
                || pod_owners.iter().any(|owner| {
                    claim_uid == Some(owner.uid.as_str())
                        || (owner.kind == "SandboxClaim" && owner.name == claim_name)
                        || (owner.kind == "Sandbox"
                            && owner.api_version.starts_with("agents.x-k8s.io/")
                            && member_names.contains(owner.name.as_str()))
                        || original
                            .members
                            .iter()
                            .any(|member| member.uid == owner.uid)
                })
            {
                return Ok(CleanupObservation::Pending(
                    "native member Pods remain present",
                ));
            }
            let pool = &original.request.pool;
            if !pod_owners.iter().any(|owner| {
                owner.kind == "Sandbox" && owner.api_version.starts_with("agents.x-k8s.io/")
            }) && (associated(pod, pool)
                || warm_pool_label_matches(pod, &pool.name, &pods::name_hash(&pool.name)))
            {
                return Err(unavailable("native Pod parent finality remains uncertain"));
            }
        }
        Ok(CleanupObservation::Absent {
            pod_list_version: snapshot.version.clone(),
        })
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
    cursors: BTreeSet<String>,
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
        let observed = page
            .metadata
            .resource_version
            .as_ref()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| unavailable("native cleanup inventory has no version"))?;
        if next.version.as_ref().is_some_and(|v| v != observed) {
            return Err(unavailable(
                "native cleanup inventory changed between pages",
            ));
        }
        next.version = Some(observed.clone());
        for object in &page.items {
            if !next.identities.insert(
                object
                    .uid()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| rejected("native cleanup object has no UID"))?,
            ) {
                return Err(rejected("native cleanup inventory repeats an identity"));
            }
            if next.identities.len() > 10_000 {
                return Err(unavailable("native cleanup inventory exceeds its bound"));
            }
        }
        next.pages += 1;
        next.cursor = page.metadata.continue_.clone().filter(|v| !v.is_empty());
        if let Some(cursor) = &next.cursor {
            if cursor.len() > 16_384 || !next.cursors.insert(cursor.clone()) {
                return Err(unavailable("native cleanup inventory did not advance"));
            }
            if next.pages >= 100 {
                return Err(unavailable(
                    "native cleanup inventory exceeds its page bound",
                ));
            }
        }
        let complete = next.cursor.is_none();
        *self = next;
        Ok(complete)
    }
}
