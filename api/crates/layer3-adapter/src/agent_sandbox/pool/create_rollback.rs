use kube::{api::ListParams, ResourceExt};

use super::{
    api_error, claims, cleanup_inventory, model, rejected, unavailable, AgentSandboxPools,
    NativePoolClaim, NativePoolCleanup, Result,
};
use crate::agent_sandbox::{allocation_dispatch, parse_handle};
use crate::create_allocation::{
    AllocationResource, AllocationRollbackJournal, CreateAllocationClaim, CreateAllocationFinality,
    CreateAllocationRollback, RecordedAllocationPost,
};
use crate::HomeVolumeScope;

pub(super) struct ClaimRollbackGuard<'a> {
    rollback: &'a CreateAllocationRollback,
    journal: &'a dyn AllocationRollbackJournal,
    record: &'a RecordedAllocationPost,
}

impl ClaimRollbackGuard<'_> {
    pub(super) async fn confirm(&self) -> Result<()> {
        if self
            .journal
            .fenced_post(self.rollback, AllocationResource::Claim)
            .await?
            .as_ref()
            != Some(self.record)
        {
            return Err(unavailable("Create rollback Claim custody changed"));
        }
        Ok(())
    }
}

impl AgentSandboxPools {
    pub(in crate::agent_sandbox) async fn finalize_create_claim(
        &self,
        rollback: &CreateAllocationRollback,
        target: &CreateAllocationClaim,
        journal: &dyn AllocationRollbackJournal,
        home_scope: &HomeVolumeScope,
        mut record: RecordedAllocationPost,
        bound_runtime: Option<&crate::RuntimeHandle>,
    ) -> Result<Option<CreateAllocationFinality>> {
        let desired = model::claim(&self.config, &target.request)?;
        self.validate_create_claim(rollback, target, home_scope, &record, &desired)?;
        if record.refused {
            return self
                .finalize_refused_claim(rollback, target, journal, &record, bound_runtime)
                .await;
        }
        let fresh_claim = match self
            .claims
            .get_opt(&record.post.name)
            .await
            .map_err(api_error)?
        {
            Some(mut actual) => {
                let object = allocation_dispatch::observe(&record.post, &actual)?;
                actual.metadata.deletion_timestamp = None;
                claims::verify_claim(&actual, &desired)?;
                let claim = claims::receipt(&target.request, &actual)?;
                if record
                    .object
                    .as_ref()
                    .is_some_and(|original| original.uid != object.uid)
                    || target.recorded.as_ref().is_some_and(|original| {
                        original.request != claim.request
                            || original.name != claim.name
                            || original.uid != claim.uid
                            || original
                                .sandbox_name
                                .as_ref()
                                .is_some_and(|name| claim.sandbox_name.as_ref() != Some(name))
                    })
                {
                    return Err(rejected("Create rollback Claim identity changed"));
                }
                journal.observe_post(&record.post, &object).await?;
                let Some(current) = journal
                    .fenced_post(rollback, AllocationResource::Claim)
                    .await?
                else {
                    return Ok(None);
                };
                if current.post != record.post
                    || current
                        .object
                        .as_ref()
                        .is_none_or(|original| original.uid != object.uid)
                {
                    return Ok(None);
                }
                record = current;
                Some(claim)
            }
            None => None,
        };
        let Some(claim_object) = record.object.as_ref() else {
            return Ok(None);
        };
        let prior = record.claim_cleanup.as_ref();
        let original = prior.cloned().unwrap_or_else(|| NativePoolCleanup {
            request: target.request.clone(),
            claim: fresh_claim.or_else(|| target.recorded.clone()).or_else(|| {
                Some(NativePoolClaim {
                    name: record.post.name.clone(),
                    uid: claim_object.uid.clone(),
                    resource_version: claim_object.resource_version.clone(),
                    request: target.request.clone(),
                    sandbox_name: None,
                })
            }),
            members: Vec::new(),
        });
        if original.request != target.request
            || original
                .claim
                .as_ref()
                .is_none_or(|claim| claim.uid != claim_object.uid)
        {
            return Err(rejected("Create rollback cleanup belongs to another Claim"));
        }
        let next = self.plan_cleanup(&original).await?;
        if bound_runtime.is_some_and(|handle| {
            parse_handle(handle).map_or(true, |(name, uid)| {
                !next
                    .members
                    .iter()
                    .any(|member| member.name == name && member.uid == uid)
            })
        }) {
            return Err(rejected("Create rollback lost its bound native Sandbox"));
        }
        if prior != Some(&next) {
            journal
                .checkpoint_claim_cleanup(rollback, &record, &next)
                .await?;
            return Ok(None);
        }
        let guard = ClaimRollbackGuard {
            rollback,
            journal,
            record: &record,
        };
        match self.cleanup_compute(&next, Some(&guard)).await {
            Ok(()) => {}
            Err(crate::AdapterError::Unavailable(_)) => return Ok(None),
            Err(error) => return Err(error),
        }
        let Some(claim_list_version) = self.absent_create_claim(&record.post.name).await? else {
            return Ok(None);
        };
        let (members, controller_list_version) =
            cleanup_inventory::complete_with_version(&self.members).await?;
        if controller_list_version == "0"
            || members.iter().any(|member| {
                member.namespace().as_deref() != Some(self.config.namespace.as_str())
                    || next
                        .members
                        .iter()
                        .any(|original| original.name == member.name_any())
                    || member
                        .metadata
                        .owner_references
                        .iter()
                        .flatten()
                        .any(|owner| owner.uid == claim_object.uid)
            })
        {
            return Ok(None);
        }
        let pod_list_version = self.cleanup_pod_absence_version(&next).await?;
        if pod_list_version == "0"
            || self.absent_create_claim(&record.post.name).await?.is_none()
            || journal
                .fenced_post(rollback, AllocationResource::Claim)
                .await?
                .as_ref()
                != Some(&record)
        {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: None,
            claim: Some(claim_object.clone()),
            claim_list_version: Some(claim_list_version),
            claim_compute_inventory: None,
            claim_cleanup: Some(next),
            controller_list_version,
            pod_list_version,
        }))
    }

    async fn finalize_refused_claim(
        &self,
        rollback: &CreateAllocationRollback,
        target: &CreateAllocationClaim,
        journal: &dyn AllocationRollbackJournal,
        record: &RecordedAllocationPost,
        bound_runtime: Option<&crate::RuntimeHandle>,
    ) -> Result<Option<CreateAllocationFinality>> {
        if record.object.is_some() || target.recorded.is_some() || bound_runtime.is_some() {
            return Err(rejected("refused Create has a native Claim identity"));
        }
        let name = &record.post.name;
        if self.absent_create_claim(name).await?.is_none() {
            return Ok(None);
        }
        let (members, controller_list_version) =
            cleanup_inventory::complete_with_version(&self.members).await?;
        if controller_list_version == "0"
            || members.iter().any(|member| {
                member.namespace().as_deref() != Some(self.config.namespace.as_str())
                    || member.name_any() == *name
                    || member
                        .metadata
                        .owner_references
                        .iter()
                        .flatten()
                        .any(|owner| owner.kind == "SandboxClaim" && owner.name == *name)
            })
        {
            return Ok(None);
        }
        let pod_list_version = self
            .cleanup_pod_absence_version(&NativePoolCleanup {
                request: target.request.clone(),
                claim: None,
                members: Vec::new(),
            })
            .await?;
        let Some(claim_list_version) = self.absent_create_claim(name).await? else {
            return Ok(None);
        };
        if pod_list_version == "0"
            || journal
                .fenced_post(rollback, AllocationResource::Claim)
                .await?
                .as_ref()
                != Some(record)
        {
            return Ok(None);
        }
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: None,
            claim: None,
            claim_list_version: Some(claim_list_version),
            claim_compute_inventory: None,
            claim_cleanup: None,
            controller_list_version,
            pod_list_version,
        }))
    }

    fn validate_create_claim(
        &self,
        rollback: &CreateAllocationRollback,
        target: &CreateAllocationClaim,
        home_scope: &HomeVolumeScope,
        record: &RecordedAllocationPost,
        desired: &kube::api::DynamicObject,
    ) -> Result<()> {
        if record.post.allocation != rollback.allocation
            || record.post.resource != AllocationResource::Claim
            || record.post.name != desired.name_any()
            || record.post.request_digest != allocation_dispatch::request_digest(desired)?
            || record.post.namespace != self.config.namespace
            || self.create_scope.as_ref() != Some(&record.post.scope)
            || target.request.home.scope.as_ref() != Some(home_scope)
            || target.request.home.sandbox_id != rollback.allocation.sandbox_id
            || target.request.runtime_generation != rollback.allocation.runtime_generation
        {
            return Err(rejected(
                "Create rollback Claim belongs to another provider allocation",
            ));
        }
        Ok(())
    }

    async fn absent_create_claim(&self, name: &str) -> Result<Option<String>> {
        let page = self
            .claims
            .list(&ListParams::default().fields(&format!("metadata.name={name}")))
            .await
            .map_err(api_error)?;
        if !page.items.is_empty()
            || page
                .metadata
                .continue_
                .is_some_and(|token| !token.is_empty())
        {
            return Ok(None);
        }
        let version = page
            .metadata
            .resource_version
            .filter(|version| !version.is_empty() && version != "0")
            .ok_or_else(|| unavailable("Create rollback Claim list has no provider version"))?;
        Ok(Some(version))
    }
}
