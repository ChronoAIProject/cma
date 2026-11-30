//! Read-only confirmation for a marked pool that already has zero spare capacity.
use super::{
    claims,
    drain::{depends_on, original, retirement_marker, verify_spare_drain_annotation},
    management, model, rejected,
    retirement_inventory::{associated, RetirementInventory},
    spare_inventory::{
        assignment_names, has_spare_dependents, prove_detached_from_pool, prove_unclaimed_spare,
    },
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest,
    NativePoolDrainStatus, NativePoolHomeOrigin, Result, API_VERSION, DIGEST_ANNOTATION,
    NATIVE_HOME_ANNOTATION, OWNER_LABEL,
};
use crate::{AdapterError, HomeVolumeAttachment};
use kube::{api::DynamicObject, ResourceExt};
use std::collections::{BTreeMap, BTreeSet};

struct Retained<'a> {
    claim: &'a NativePoolClaim,
    home: Option<&'a NativePoolHomeOrigin>,
    terminal: bool,
}

impl AgentSandboxPools {
    /// `None` requests the full mutation proof for a live spare. Confirmation
    /// uses identity and absence evidence only and issues no provider writes.
    pub(super) async fn observe_zero_spare_drain(
        &self,
        binding: &NativePoolBinding,
        pool: &DynamicObject,
        homes: &[HomeVolumeAttachment],
        adopted_claims: &[NativePoolClaim],
        terminal_claim_uids: &BTreeSet<String>,
    ) -> Result<Option<NativePoolDrainStatus>> {
        if homes.len().saturating_add(adopted_claims.len()) > 10_000 {
            return Err(rejected("native drain homes exceed their bound"));
        }
        let snapshot = self.retirement_inventory_snapshot().await?;
        let Some(origins) = self.observe_home_origins(homes, &snapshot)? else {
            return Ok(Some(NativePoolDrainStatus::Pending));
        };
        let retained =
            self.drain_retained(binding, &origins, adopted_claims, terminal_claim_uids)?;
        let status = self.verify_zero_spares(binding, &retained, &snapshot)?;
        let Some(status) = status else {
            return Ok(None);
        };
        let current = self.read_spare_drain_pool(binding).await?;
        let Some(current) = current else {
            return Ok(Some(NativePoolDrainStatus::Pending));
        };
        retirement_marker(&current)?;
        verify_spare_drain_annotation(&current, binding)?;
        let observed = management::status(binding.clone(), &current)?;
        if current.metadata.deletion_timestamp.is_some()
            || current
                .resource_version()
                .as_ref()
                .is_none_or(String::is_empty)
            || current.resource_version() != pool.resource_version()
            || observed.desired_replicas != 0
            || !observed.observed
            || observed.ready_replicas != 0
        {
            return Ok(Some(NativePoolDrainStatus::Pending));
        }
        Ok(Some(status))
    }

    // The marked, read-only observation uses the original pool metadata.
    // The later mutation path still verifies the complete pool and template.
    pub(super) async fn read_spare_drain_pool(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<Option<DynamicObject>> {
        let digest = model::policy_digest(
            &self.config.namespace,
            &self.config.deployment,
            &binding.pod_policy,
            &binding.spec,
        )?;
        if binding.config_sha256 != digest
            || binding.name != model::pool_name(&digest)
            || binding.template_name != format!("cma-template-{}", &digest[..48])
            || ![&binding.uid, &binding.template_uid]
                .into_iter()
                .all(|uid| super::super::model::dns_label(uid))
        {
            return Err(rejected("native retirement binding has another authority"));
        }
        let pool = self
            .pools
            .get_opt(&binding.name)
            .await
            .map_err(super::api_error)?;
        if let Some(pool) = &pool {
            if pool.uid().as_deref() != Some(binding.uid.as_str()) {
                return Err(AdapterError::NativePoolBindingUidMismatch);
            }
            if pool.name_any() != binding.name
                || pool.namespace().as_deref() != Some(self.config.namespace.as_str())
                || pool.types.as_ref().is_none_or(|types| {
                    types.api_version != API_VERSION || types.kind != "SandboxWarmPool"
                })
                || pool.labels().get(OWNER_LABEL) != Some(&self.config.deployment)
                || pool.annotations().get(DIGEST_ANNOTATION) != Some(&binding.config_sha256)
                || pool.resource_version().as_deref().is_none_or(str::is_empty)
                || !super::retirement_inventory::owners(pool).is_empty()
            {
                return Err(rejected("native retirement pool metadata changed"));
            }
        }
        Ok(pool)
    }

    fn observe_home_origins(
        &self,
        homes: &[HomeVolumeAttachment],
        snapshot: &RetirementInventory,
    ) -> Result<Option<Vec<NativePoolHomeOrigin>>> {
        let mut origins = Vec::new();
        for home in homes {
            home.validate_for(&home.request.sandbox_id)?;
            let origin = if let Some(origin) = &home.receipt.native_authority {
                (**origin).clone()
            } else {
                // Legacy storage persists its lineage on the detached PVC.
                let Some(volume) = original(
                    &snapshot.volumes,
                    &home.receipt.storage_reference,
                    &home.receipt.storage_generation,
                )?
                else {
                    return Ok(None);
                };
                let encoded = volume
                    .annotations()
                    .get(NATIVE_HOME_ANNOTATION)
                    .filter(|encoded| encoded.len() <= 128 * 1024)
                    .ok_or_else(|| rejected("native drain legacy home authority is absent"))?;
                let origin: NativePoolHomeOrigin = serde_json::from_str(encoded)
                    .map_err(|_| rejected("native drain legacy home authority is invalid"))?;
                if origin.pvc_uid != home.receipt.storage_generation
                    || origin.storage_reference()? != home.receipt.storage_reference
                    || !super::retirement_inventory::owners(volume).is_empty()
                {
                    return Err(rejected("native drain legacy home authority changed"));
                }
                let mut observed = volume.clone();
                observed.metadata.deletion_timestamp = None;
                self.volume_candidate(&observed, &origin, true)?;
                origin
            };
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &home.request,
            )?;
            origins.push(origin);
        }
        Ok(Some(origins))
    }

    fn drain_retained<'a>(
        &self,
        binding: &NativePoolBinding,
        origins: &'a [NativePoolHomeOrigin],
        claims: &'a [NativePoolClaim],
        terminal_claim_uids: &BTreeSet<String>,
    ) -> Result<Vec<Retained<'a>>> {
        let mut retained: Vec<_> = origins
            .iter()
            .map(|origin| Retained {
                claim: &origin.claim,
                home: Some(origin),
                terminal: false,
            })
            .collect();
        retained.extend(claims.iter().map(|claim| Retained {
            claim,
            home: None,
            terminal: terminal_claim_uids.contains(&claim.uid),
        }));
        let mut keys = BTreeSet::new();
        for entry in &retained {
            let claim = entry.claim;
            let name = claim
                .sandbox_name
                .as_deref()
                .filter(|name| super::super::model::dns_label(name))
                .ok_or_else(|| rejected("native drain Claim has no persisted assignment"))?;
            let expected = model::claim(&self.config, &claim.request)?;
            if claim.request.pool != *binding
                || claim.name != expected.name_any()
                || !super::super::model::dns_label(&claim.uid)
                || !keys.insert(("claim", claim.uid.as_str()))
                || !keys.insert(("claim-name", claim.name.as_str()))
                || !keys.insert(("member-name", name))
                || entry.home.is_some_and(|home| {
                    !keys.insert(("member", &home.sandbox_uid))
                        || !keys.insert(("pvc", &home.pvc_uid))
                })
            {
                return Err(rejected("native drain retained authority is ambiguous"));
            }
        }
        Ok(retained)
    }

    fn verify_zero_spares(
        &self,
        binding: &NativePoolBinding,
        retained: &[Retained<'_>],
        snapshot: &RetirementInventory,
    ) -> Result<Option<NativePoolDrainStatus>> {
        for pool in &snapshot.pools {
            if pool.name_any() == binding.name {
                if pool.uid().as_deref() != Some(&binding.uid) {
                    return Err(AdapterError::NativePoolBindingUidMismatch);
                }
            } else if pool
                .data
                .pointer("/spec/sandboxTemplateRef/name")
                .and_then(|v| v.as_str())
                == Some(binding.template_name.as_str())
            {
                return Err(rejected("native drain template has another Pool"));
            }
        }
        for claim in &snapshot.claims {
            let known = retained.iter().any(|entry| {
                claim.name_any() == entry.claim.name
                    || claim.uid().as_deref() == Some(&entry.claim.uid)
            });
            if !known && !claim_is_unrelated(claim, binding, &self.config.deployment) {
                return Err(AdapterError::NativePoolDrainUnrecordedClaim);
            }
        }

        let mut pending = false;
        let mut owned_members = BTreeMap::new();
        let mut adopted_members = BTreeMap::new();
        let mut owned_volumes = BTreeSet::new();
        for entry in retained {
            let claim = original(&snapshot.claims, &entry.claim.name, &entry.claim.uid)?;
            let name = entry
                .claim
                .sandbox_name
                .as_deref()
                .expect("validated assignment");
            let member = match entry.home {
                Some(home) => original(&snapshot.members, name, &home.sandbox_uid)?,
                None => snapshot
                    .members
                    .iter()
                    .find(|member| member.name_any() == name),
            };
            if let Some(claim) = claim {
                let desired = model::claim(&self.config, &entry.claim.request)?;
                let mut observed = claim.clone();
                observed.metadata.deletion_timestamp = None;
                claims::verify_claim(&observed, &desired)?;
                if claims::receipt(&entry.claim.request, claim)?
                    .sandbox_name
                    .as_deref()
                    != Some(name)
                    || assignment_names(claim).any(|assigned| assigned != name)
                {
                    return Err(AdapterError::NativePoolDrainUnrecordedClaim);
                }
            }
            if let Some(member) = member {
                self.cleanup_member(member, entry.claim)?;
                verify_claim_labels(member, entry.claim)?;
            }
            if snapshot.members.iter().any(|candidate| {
                depends_on(candidate, &entry.claim.name, &entry.claim.uid)
                    && member.is_none_or(|member| candidate.uid() != member.uid())
            }) {
                return Err(AdapterError::NativePoolDrainUnrecordedClaim);
            }
            let volume = if let Some(home) = entry.home {
                original(&snapshot.volumes, &home.storage_reference()?, &home.pvc_uid)?
            } else {
                None
            };
            match (claim, member) {
                (Some(claim), Some(member)) => {
                    let uid = member.uid().expect("verified member UID");
                    // Even a terminating retained member must be detached before
                    // it can be excluded from the set of possible spares.
                    let mut live = member.clone();
                    live.metadata.deletion_timestamp = None;
                    prove_detached_from_pool(binding, claim, &live)?;
                    pending |= claim.metadata.deletion_timestamp.is_some()
                        || member.metadata.deletion_timestamp.is_some();
                    owned_members.insert(uid.clone(), name.to_owned());
                    if entry.home.is_none() {
                        adopted_members.insert(uid, name.to_owned());
                    }
                    if let Some(volume) = volume {
                        pending |= volume.metadata.deletion_timestamp.is_some();
                        owned_volumes.insert(volume.uid().expect("verified volume UID"));
                    } else if entry.home.is_some() {
                        pending = true;
                    }
                }
                (None, None) if (entry.terminal || entry.home.is_some()) && volume.is_none() => {
                    if retained_dependents(snapshot, entry, name) {
                        pending = true;
                    }
                }
                _ => pending = true,
            }
        }
        for member in &snapshot.members {
            if !owned_members
                .values()
                .any(|name| name == &member.name_any())
                && prove_unclaimed_spare(binding, member)?.is_some()
            {
                // The caller still has to pass the original mutation inventory.
                return Ok(None);
            }
        }
        if pending
            || has_spare_dependents(
                binding,
                &snapshot.members,
                &snapshot.volumes,
                &snapshot.pods,
                &owned_members,
                &adopted_members,
                &owned_volumes,
            )?
        {
            return Ok(Some(NativePoolDrainStatus::Pending));
        }
        Ok(Some(NativePoolDrainStatus::Confirmed))
    }
}

fn verify_claim_labels(member: &DynamicObject, claim: &NativePoolClaim) -> Result<()> {
    if member
        .labels()
        .get("agents.x-k8s.io/claim-uid")
        .is_some_and(|label| label != &claim.uid)
        || member
            .data
            .pointer("/spec/podTemplate/metadata/labels/agents.x-k8s.io~1claim-uid")
            .is_some_and(|label| label.as_str() != Some(claim.uid.as_str()))
    {
        return Err(AdapterError::NativePoolDrainUnrecordedClaim);
    }
    Ok(())
}

fn retained_dependents(snapshot: &RetirementInventory, entry: &Retained<'_>, name: &str) -> bool {
    let member_uid = entry.home.map_or("", |home| home.sandbox_uid.as_str());
    let storage = format!("home-{name}");
    let tracking = super::super::pods::name_hash(name);
    snapshot
        .volumes
        .iter()
        .any(|volume| volume.name_any() == storage || depends_on(volume, name, member_uid))
        || snapshot.pods.iter().any(|pod| {
            depends_on(pod, name, member_uid)
                || pod.labels().get(super::super::pods::TRACKING_LABEL) == Some(&tracking)
        })
}

fn claim_is_unrelated(
    claim: &DynamicObject,
    binding: &NativePoolBinding,
    deployment: &str,
) -> bool {
    let pool = claim
        .data
        .pointer("/spec/warmPoolRef/name")
        .and_then(|v| v.as_str());
    let template = claim
        .data
        .pointer("/spec/sandboxTemplateRef/name")
        .and_then(|v| v.as_str());
    if pool == Some(binding.name.as_str())
        || template == Some(binding.template_name.as_str())
        || associated(claim, binding)
    {
        return false;
    }
    let disjoint_reference = pool
        .or(template)
        .is_some_and(super::super::model::dns_label);
    match claim.annotations().get("cma/pool-claim-request") {
        Some(encoded) => {
            let request = (encoded.len() <= 128 * 1024)
                .then(|| serde_json::from_str::<NativePoolClaimRequest>(encoded).ok())
                .flatten();
            request.map_or(disjoint_reference, |request| {
                request.pool.uid != binding.uid
                    && request.pool.name != binding.name
                    && request.pool.template_uid != binding.template_uid
                    && request.pool.template_name != binding.template_name
            })
        }
        None => {
            disjoint_reference
                || claim
                    .labels()
                    .get(OWNER_LABEL)
                    .is_none_or(|owner| owner != deployment)
        }
    }
}
