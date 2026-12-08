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
    model, rejected, unavailable, AgentSandboxPools, NativePoolBinding, NativePoolClaim,
    NativePoolCleanup, NativePoolMember, Result, API_VERSION, OWNER_LABEL,
};

use super::super::{model::dns_label, pods, watch_read};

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
        let Some(pod) = watch_read::get_opt(&self.pods, name, self.has_reflector())
            .await
            .map_err(api_error)?
        else {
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
        let Some(pod) = watch_read::get_opt(&self.pods, name, self.has_reflector())
            .await
            .map_err(api_error)?
        else {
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
        let use_watch = self.has_reflector();
        for pvc_name in candidates {
            let Some(volume) = watch_read::get_opt(&self.volumes, &pvc_name, use_watch)
                .await
                .map_err(api_error)?
            else {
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
        let use_watch = self.has_reflector();
        let mut owned = Vec::new();
        for candidate in candidates {
            let Some(member) = watch_read::get_opt(&self.members, candidate, use_watch)
                .await
                .map_err(api_error)?
            else {
                continue;
            };
            self.cleanup_member(&member, claim)?;
            let pvc_uid = if claim.request.home.policy.is_native_vct() {
                let volume = watch_read::get_opt(
                    &self.volumes,
                    &format!("home-{}", member.name_any()),
                    use_watch,
                )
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
        let use_watch = self.has_reflector();
        let mut version: Option<String> = None;
        for candidate in &member_names {
            let Some(pod) = watch_read::get_opt(&self.pods, candidate, use_watch)
                .await
                .map_err(api_error)?
            else {
                continue;
            };
            if pod.namespace().as_deref() != Some(&self.config.namespace) {
                return Err(rejected("native cleanup Pod is outside its namespace"));
            }
            if let Some(rv) = pod.resource_version().filter(|v| !v.is_empty() && v != "0") {
                version = Some(rv);
            }
            let pod_name = pod.name_any();
            let pod_claim_uid = pod.labels().get(CLAIM_UID_LABEL).map(String::as_str);
            let tracking = pod.labels().get(pods::TRACKING_LABEL);
            let pod_owners = owners(&pod);
            if member_names.contains(pod_name.as_str())
                || tracking.is_some_and(|label| tracking_hashes.contains(label))
                || claim_uid.is_some_and(|uid| pod_claim_uid == Some(uid))
                || pod_owners.iter().any(|owner| {
                    claim_uid == Some(owner.uid.as_str())
                        || (owner.kind == "SandboxClaim" && owner.name == claim_name)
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
            // A late member may lose its Sandbox owner reference before its
            // identity reaches the cleanup plan. Pool evidence still blocks.
            if !pod_owners.iter().any(is_sandbox_owner)
                && cleanup_pod_pool_associated(&pod, &original.request.pool)
            {
                return Err(unavailable("native Pod parent finality remains uncertain"));
            }
            for owner in pod_owners {
                if !is_sandbox_owner(owner) {
                    continue;
                }
                if member_names.contains(owner.name.as_str()) {
                    return Ok(CleanupObservation::Pending(
                        "native member Pods remain present",
                    ));
                }
                if let Some(live) = watch_read::get_opt(&self.members, &owner.name, use_watch)
                    .await
                    .map_err(api_error)?
                    .filter(|member| member.uid().as_deref() == Some(&owner.uid))
                {
                    if live.namespace().as_deref() != Some(&self.config.namespace) {
                        return Err(rejected("native cleanup member inventory is ambiguous"));
                    }
                    if owners(&live)
                        .iter()
                        .any(|o| claim_uid == Some(o.uid.as_str()) || o.name == claim_name)
                    {
                        return Ok(CleanupObservation::Pending(
                            "native claim still owns a running member",
                        ));
                    }
                    continue;
                }

                if pod_owners.len() != 1
                    || owner.controller != Some(true)
                    || !dns_label(&owner.uid)
                    || tracking.map_or(pod_name != owner.name, |label| {
                        label != &pods::name_hash(&owner.name)
                    })
                    || !foreign_orphan(&pod, &owner.name, &original.request.pool)
                {
                    return Err(unavailable("native Pod parent finality remains uncertain"));
                }
                tracing::warn!(
                    namespace = %self.config.namespace,
                    pod = %pod_name,
                    pod_uid = ?pod.metadata.uid,
                    member = %owner.name,
                    member_uid = %owner.uid,
                    control_plane = ?pod.labels().get(OWNER_LABEL),
                    "unrelated native Sandbox orphan Pod requires provider cleanup"
                );
            }
        }
        Ok(CleanupObservation::Absent {
            pod_list_version: version.unwrap_or_else(|| "absent-get".into()),
        })
    }
}

fn is_sandbox_owner(
    owner: &k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference,
) -> bool {
    owner.kind == "Sandbox" && owner.api_version.starts_with("agents.x-k8s.io/")
}

fn foreign_orphan(pod: &DynamicObject, member_name: &str, pool: &NativePoolBinding) -> bool {
    let labels = pod.labels();
    // The controller names cold members after their Claim. The caller has
    // already checked the retiring Claim name and any known Claim UID.
    if member_name
        .strip_prefix("cma-claim-")
        .is_some_and(|hash| hash.len() == 48 && lower_hex(hash))
        && labels
            .get(CLAIM_UID_LABEL)
            .is_some_and(|uid| dns_label(uid))
    {
        return true;
    }
    // Warm members keep their generated pool-based names after adoption.
    // Require the Pod template's config label to corroborate that name,
    // and preserve finality when other metadata points to the retiring pool.
    labels
        .get("cma/pool-config")
        .filter(|hash| hash.len() == 52 && lower_hex(hash))
        .is_some_and(|hash| {
            let member_pool = model::pool_name(hash);
            member_pool != pool.name
                && member_name
                    .strip_prefix(&member_pool)
                    .and_then(|suffix| suffix.strip_prefix('-'))
                    .is_some_and(dns_label)
        })
        && !cleanup_pod_pool_associated(pod, pool)
}

fn cleanup_pod_pool_associated(pod: &DynamicObject, pool: &NativePoolBinding) -> bool {
    associated(pod, pool) || warm_pool_label_matches(pod, &pool.name, &pods::name_hash(&pool.name))
}

fn lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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
