//! Drain only spare capacity; retained runtime upgrades govern later deletion.
use super::{
    api_error,
    cleanup_inventory::complete,
    management, rejected,
    retirement::RETIRING,
    spare_inventory::{
        has_spare_dependents, prove_detached_from_pool, prove_unclaimed_spare, UnclaimedSpare,
    },
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolDrainStatus, Result,
};
use crate::HomeVolumeAttachment;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    Api, Resource, ResourceExt,
};
use std::collections::{BTreeMap, BTreeSet};

const SPARE_DRAIN: &str = "cma/native-pool-spare-drain-v1";

struct DrainInventory {
    spares: Vec<UnclaimedSpare>,
    spare_dependents: bool,
}

impl AgentSandboxPools {
    /// Check drain evidence for an original, already-zero pool. Positive pools
    /// await a controller that deletes members with identity preconditions.
    pub async fn drain_pool(
        &self,
        binding: &NativePoolBinding,
        homes: &[HomeVolumeAttachment],
        adopted_claims: &[NativePoolClaim],
    ) -> Result<()> {
        let Some(pool) = self
            .checked_drain_pool(binding, homes, adopted_claims)
            .await?
        else {
            return Ok(());
        };
        // The WarmPool controller selects members from its cache and deletes
        // them by name. A pool CAS cannot fence those member deletes.
        if management::target(&pool)? != 0 {
            return Err(crate::AdapterError::Unsupported(
                "native pool drain requires UID and resourceVersion preconditions on controller member deletes".into(),
            ));
        }
        Ok(())
    }

    /// Drain spare capacity without delegating unfenced member deletes to the
    /// WarmPool controller: orphan-delete a positive or spare-bearing
    /// `SandboxWarmPool` with UID+resourceVersion preconditions, confirm it is
    /// absent, then foreground-delete each proven unclaimed spare `Sandbox`
    /// individually with UID+resourceVersion preconditions.
    #[cfg(test)]
    pub(super) async fn request_spare_drain(
        &self,
        binding: &NativePoolBinding,
        homes: &[HomeVolumeAttachment],
        claims: &[NativePoolClaim],
    ) -> Result<NativePoolDrainStatus> {
        self.request_spare_drain_with_evidence(binding, homes, claims, &BTreeSet::new())
            .await
    }

    pub(super) async fn request_spare_drain_with_evidence(
        &self,
        binding: &NativePoolBinding,
        homes: &[HomeVolumeAttachment],
        adopted_claims: &[NativePoolClaim],
        terminal_claim_uids: &BTreeSet<String>,
    ) -> Result<NativePoolDrainStatus> {
        // Confirmation also relies on the recorded template identity, even
        // when the original template no longer exists in the provider.
        if binding.config_sha256.get(..48).is_none_or(|prefix| {
            binding.template_name.strip_prefix("cma-template-") != Some(prefix)
        }) || !super::super::model::dns_label(&binding.template_uid)
        {
            return Err(rejected(
                "native spare drain binding has another template authority",
            ));
        }
        let pool = self.read_retirement_pool(binding).await?;
        let mut deleted_pool = false;
        if let Some(pool) = pool {
            retirement_marker(&pool)?;
            verify_spare_drain_annotation(&pool, binding)?;
            if pool.metadata.deletion_timestamp.is_some() {
                return Ok(NativePoolDrainStatus::Pending);
            }
            if management::target(&pool)? == 0 {
                if let Some(status) = self
                    .observe_zero_spare_drain(
                        binding,
                        &pool,
                        homes,
                        adopted_claims,
                        terminal_claim_uids,
                    )
                    .await?
                {
                    return Ok(status);
                }
            }
            self.retirement_definitions(binding).await?;
            let inventory = self.drain_inventory(binding, homes, adopted_claims).await?;
            let (_, current) = self.retirement_definitions(binding).await?;
            if let Some(current) = current {
                retirement_marker(&current)?;
                verify_spare_drain_annotation(&current, binding)?;
                if current.metadata.deletion_timestamp.is_some() {
                    return Ok(NativePoolDrainStatus::Pending);
                }
                if management::target(&current)? == 0 && inventory.spares.is_empty() {
                    let state = management::status(binding.clone(), &current)?;
                    if state.desired_replicas != 0
                        || !state.observed
                        || state.ready_replicas != 0
                        || inventory.spare_dependents
                    {
                        return Ok(NativePoolDrainStatus::Pending);
                    }
                    return Ok(NativePoolDrainStatus::Confirmed);
                }
                let version = current
                    .resource_version()
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| rejected("native spare drain pool has no resource version"))?;
                let params = DeleteParams {
                    preconditions: Some(Preconditions {
                        uid: Some(binding.uid.clone()),
                        resource_version: Some(version),
                    }),
                    propagation_policy: Some(PropagationPolicy::Orphan),
                    ..Default::default()
                };
                let result = self.pools.delete(&binding.name, &params).await;
                let (_, after) = self.retirement_definitions(binding).await?;
                if let Some(after) = after {
                    if after.metadata.deletion_timestamp.is_some() {
                        return Ok(NativePoolDrainStatus::Pending);
                    }
                    result.map_err(fenced_pool_delete_error)?;
                    return Err(rejected(
                        "native spare drain pool deletion was not retained",
                    ));
                }
                deleted_pool = true;
            }
        }
        // The SandboxWarmPool is confirmed absent; re-read complete inventory so
        // every orphaned spare is deleted with its fresh UID and resourceVersion.
        self.retirement_definitions(binding).await?;
        let inventory = self.drain_inventory(binding, homes, adopted_claims).await?;
        let (_, current) = self.retirement_definitions(binding).await?;
        if current.is_some() {
            return Err(rejected("native spare drain pool reappeared"));
        }
        if !inventory.spares.is_empty() {
            if inventory.spares.iter().any(|spare| !spare.has_pool_label) {
                return Err(rejected(
                    "native drain spare Sandbox lacks warm-pool membership label",
                ));
            }
            for spare in &inventory.spares {
                if !spare.deleting {
                    delete_unclaimed_spare(&self.members, spare).await?;
                }
            }
            return Ok(NativePoolDrainStatus::Pending);
        }
        if inventory.spare_dependents || deleted_pool {
            return Ok(NativePoolDrainStatus::Pending);
        }
        Ok(NativePoolDrainStatus::Confirmed)
    }

    async fn checked_drain_pool(
        &self,
        binding: &NativePoolBinding,
        homes: &[HomeVolumeAttachment],
        adopted_claims: &[NativePoolClaim],
    ) -> Result<Option<DynamicObject>> {
        let (_, pool) = self.retirement_definitions(binding).await?;
        let Some(pool) = pool else { return Ok(None) };
        marked(&pool)?;
        self.drain_inventory(binding, homes, adopted_claims).await?;
        let (_, current) = self.retirement_definitions(binding).await?;
        if let Some(pool) = &current {
            marked(pool)?;
        }
        Ok(current)
    }

    async fn drain_inventory(
        &self,
        binding: &NativePoolBinding,
        homes: &[HomeVolumeAttachment],
        adopted_claims: &[NativePoolClaim],
    ) -> Result<DrainInventory> {
        if homes.len().saturating_add(adopted_claims.len()) > 10_000 {
            return Err(rejected("native drain homes exceed their bound"));
        }
        let mut identities = BTreeSet::new();
        let mut origins = Vec::new();
        for home in homes {
            home.validate_for(&home.request.sandbox_id)?;
            let origin = home
                .receipt
                .native_authority
                .as_deref()
                .ok_or_else(|| rejected("native drain home authority is absent"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &home.request,
            )?;
            if !home.request.policy.is_native_vct()
                || origin.claim.request.pool != *binding
                || !identities.insert(("claim", origin.claim.uid.clone()))
                || !identities.insert(("claim-name", origin.claim.name.clone()))
                || !identities.insert(("sandbox", origin.sandbox_uid.clone()))
                || !identities.insert(("sandbox-name", origin.claim.sandbox_name.clone().unwrap()))
                || !identities.insert(("pvc", origin.pvc_uid.clone()))
                || !identities.insert(("pvc-name", origin.storage_reference()?))
            {
                return Err(rejected(
                    "native drain home is duplicated or belongs to another pool",
                ));
            }
            origins.push(origin);
        }
        let (claims, members, volumes, pods, pools) = tokio::join!(
            complete(&self.claims),
            complete(&self.members),
            complete(&self.volumes),
            complete(&self.pods),
            complete(&self.pools),
        );
        let (claims, members, volumes, pods, pools) = (claims?, members?, volumes?, pods?, pools?);
        for pool in &pools {
            if pool.name_any() == binding.name {
                if pool.uid().as_deref() != Some(&binding.uid) {
                    return Err(rejected("native drain pool was replaced"));
                }
            } else if pool
                .data
                .pointer("/spec/sandboxTemplateRef/name")
                .and_then(|v| v.as_str())
                == Some(&binding.template_name)
            {
                return Err(rejected("native drain template has another Pool"));
            }
        }
        let mut retained = Vec::new();
        let mut owned_member_uids = BTreeMap::new();
        let mut adopted_member_uids = BTreeMap::new();
        let mut owned_volume_uids = BTreeSet::new();
        for (home, origin) in homes.iter().zip(origins) {
            let name = origin.claim.sandbox_name.as_deref().unwrap();
            let storage = origin.storage_reference()?;
            let claim = original(&claims, &origin.claim.name, &origin.claim.uid)?;
            let member = original(&members, name, &origin.sandbox_uid)?;
            let volume = original(&volumes, &storage, &origin.pvc_uid)?;
            let present = match (claim, member, volume) {
                (Some(claim), Some(member), Some(volume)) => {
                    let current = self.prove_native_home(home).await?;
                    if current.resource_version() != member.resource_version() {
                        return Err(rejected(
                            "native drain retained Sandbox changed during inventory",
                        ));
                    }
                    self.validate_native_volume(volume, origin)?;
                    prove_detached_from_pool(binding, claim, member)?;
                    retained.push(&origin.claim);
                    owned_member_uids.insert(origin.sandbox_uid.clone(), name.to_owned());
                    owned_volume_uids.insert(origin.pvc_uid.clone());
                    true
                }
                (None, None, None) => {
                    // Historical failed records remain in the database. Only
                    // complete absence of their original graph is exempted.
                    let (claim, member, volume) = tokio::join!(
                        self.claims.get_opt(&origin.claim.name),
                        self.members.get_opt(name),
                        self.volumes.get_opt(&storage),
                    );
                    if claim.map_err(api_error)?.is_some()
                        || member.map_err(api_error)?.is_some()
                        || volume.map_err(api_error)?.is_some()
                    {
                        return Err(rejected("native drain absent home reappeared"));
                    }
                    false
                }
                _ => return Err(rejected("native drain retained home is only partly absent")),
            };
            for member in &members {
                if depends_on(member, &origin.claim.name, &origin.claim.uid)
                    && (!present || member.uid().as_deref() != Some(&origin.sandbox_uid))
                {
                    return Err(rejected("native drain found an unrecorded Claim dependent"));
                }
            }
            for volume in &volumes {
                if depends_on(volume, name, &origin.sandbox_uid)
                    && (!present || volume.uid().as_deref() != Some(&origin.pvc_uid))
                {
                    return Err(rejected("native drain found an unrecorded retained PVC"));
                }
            }
            for pod in &pods {
                if depends_on(pod, name, &origin.sandbox_uid)
                    || pod.labels().get(super::super::pods::TRACKING_LABEL)
                        == Some(&super::super::pods::name_hash(name))
                {
                    let owners = pod.metadata.owner_references.as_deref().unwrap_or_default();
                    if !present
                        || owners.len() != 1
                        || owners.iter().any(|owner| {
                            owner.name != name
                                || owner.uid != origin.sandbox_uid
                                || owner.kind != "Sandbox"
                                || owner.api_version != "agents.x-k8s.io/v1beta1"
                                || owner.controller != Some(true)
                        })
                    {
                        return Err(rejected(
                            "native drain retained Pod authority is unresolved",
                        ));
                    }
                }
            }
        }
        let mut owned_members = retained
            .iter()
            .filter_map(|claim| claim.sandbox_name.clone())
            .collect::<BTreeSet<_>>();
        for expected in adopted_claims {
            let name = expected
                .sandbox_name
                .as_deref()
                .ok_or_else(|| rejected("native drain Claim has no persisted assignment"))?;
            let member = members
                .iter()
                .find(|member| member.name_any() == name)
                .ok_or_else(|| rejected("native drain Claim member is missing"))?;
            let claim = original(&claims, &expected.name, &expected.uid)?
                .ok_or_else(|| rejected("native drain original Claim is missing"))?;
            self.prove_drain_assignment(binding, expected, claim, member, &members)?;
            let member_uid = member
                .uid()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| rejected("native drain Claim member has no UID"))?;
            if !owned_members.insert(name.to_owned()) {
                return Err(rejected("native drain repeats a Claim member"));
            }
            owned_member_uids.insert(member_uid.clone(), name.to_owned());
            adopted_member_uids.insert(member_uid, name.to_owned());
            retained.push(expected);
        }
        self.verify_retained_claim_inventory(binding, &retained, &claims)?;
        let mut spares = Vec::new();
        for member in &members {
            if !owned_members.contains(&member.name_any()) {
                if let Some(spare) = prove_unclaimed_spare(binding, member)? {
                    spares.push(spare);
                }
            }
        }
        let spare_dependents = has_spare_dependents(
            binding,
            &members,
            &volumes,
            &pods,
            &owned_member_uids,
            &adopted_member_uids,
            &owned_volume_uids,
        )?;
        Ok(DrainInventory {
            spares,
            spare_dependents,
        })
    }
}

async fn delete_unclaimed_spare(api: &Api<DynamicObject>, spare: &UnclaimedSpare) -> Result<()> {
    let params = DeleteParams {
        preconditions: Some(Preconditions {
            uid: Some(spare.uid.clone()),
            resource_version: Some(spare.resource_version.clone()),
        }),
        propagation_policy: Some(PropagationPolicy::Foreground),
        ..Default::default()
    };
    match api.delete(&spare.name, &params).await {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(response)) if response.code == 404 => Ok(()),
        Err(kube::Error::Api(response)) if matches!(response.code, 409 | 412) => Err(rejected(
            "native spare Sandbox changed before fenced deletion",
        )),
        Err(error) => Err(api_error(error)),
    }
}

fn fenced_pool_delete_error(error: kube::Error) -> crate::AdapterError {
    match error {
        kube::Error::Api(response) if matches!(response.code, 409 | 412) => {
            rejected("native spare drain pool changed before fenced deletion")
        }
        other => api_error(other),
    }
}

pub(super) fn verify_spare_drain_annotation(
    pool: &DynamicObject,
    binding: &NativePoolBinding,
) -> Result<()> {
    if let Some(request) = pool.annotations().get(SPARE_DRAIN) {
        if request != &binding.uid {
            return Err(rejected("native spare drain request has another pool UID"));
        }
    }
    Ok(())
}

pub(super) fn retirement_marker(pool: &DynamicObject) -> Result<()> {
    if pool.annotations().get(RETIRING).map(String::as_str) != Some("true") {
        return Err(rejected(
            "native drain requires its original live retirement marker",
        ));
    }
    Ok(())
}

fn marked(pool: &DynamicObject) -> Result<()> {
    retirement_marker(pool)?;
    if pool.metadata.deletion_timestamp.is_some() {
        return Err(rejected(
            "native drain requires its original live retirement marker",
        ));
    }
    Ok(())
}

pub(super) fn original<'a, K: Resource>(
    resources: &'a [K],
    name: &str,
    uid: &str,
) -> Result<Option<&'a K>> {
    let mut found = None;
    for resource in resources {
        if resource.name_any() == name || resource.uid().as_deref() == Some(uid) {
            if found.is_some()
                || resource.name_any() != name
                || resource.uid().as_deref() != Some(uid)
            {
                return Err(rejected("native drain original resource was replaced"));
            }
            found = Some(resource);
        }
    }
    Ok(found)
}

pub(super) fn depends_on<K: Resource>(resource: &K, name: &str, uid: &str) -> bool {
    resource
        .meta()
        .owner_references
        .as_deref()
        .unwrap_or_default()
        .iter()
        .any(|owner| owner.name == name || owner.uid == uid)
}
