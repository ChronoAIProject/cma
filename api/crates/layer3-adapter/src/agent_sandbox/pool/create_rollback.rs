use std::collections::BTreeSet;

use kube::ResourceExt;

use super::{
    api_error, claims, cleanup::CleanupObservation, model, rejected, unavailable,
    AgentSandboxPools, NativePoolClaim, NativePoolCleanup, NativePoolMember, Result,
};
use crate::agent_sandbox::{allocation_dispatch, parse_handle, watch_read};
use crate::create_allocation::{
    AllocationObject, AllocationResource, AllocationRollbackJournal, CreateAllocationClaim,
    CreateAllocationFinality, CreateAllocationRollback, PreparedClaimRollbackJournal,
    RecordedAllocationPost,
};
use crate::HomeVolumeScope;

/// Current custody of the Claim cleanup, reconfirmed before every provider
/// deletion and after the final inventory.
pub(super) enum ClaimRollbackGuard<'a> {
    /// A cold Create's own recorded Claim POST.
    Cold {
        rollback: &'a CreateAllocationRollback,
        journal: &'a dyn AllocationRollbackJournal,
        record: &'a RecordedAllocationPost,
    },
    /// A prepared Create's checkpoint under its original operation.
    Prepared {
        rollback: &'a CreateAllocationRollback,
        journal: &'a dyn PreparedClaimRollbackJournal,
        checkpoint: &'a NativePoolCleanup,
    },
}

impl ClaimRollbackGuard<'_> {
    pub(super) async fn confirm(&self) -> Result<()> {
        let current = match self {
            Self::Cold {
                rollback,
                journal,
                record,
            } => {
                journal
                    .fenced_post(rollback, AllocationResource::Claim)
                    .await?
                    .as_ref()
                    == Some(*record)
            }
            Self::Prepared {
                rollback,
                journal,
                checkpoint,
            } => journal.prepared_cleanup(rollback).await?.as_ref() == Some(*checkpoint),
        };
        if !current {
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
        let desired = match target.recorded.as_ref() {
            Some(recorded) => model::claim_for_receipt(&self.config, recorded)?,
            None => model::claim(&self.config, &target.request)?,
        };
        self.validate_create_claim(rollback, target, home_scope, &record, &desired)?;
        if record.refused {
            return self
                .finalize_refused_claim(rollback, target, journal, &record, bound_runtime)
                .await;
        }
        let fresh_claim =
            match watch_read::get_opt(&self.claims, &record.post.name, self.has_reflector())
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
                    let custody_lost = || unavailable("Create rollback Claim custody changed");
                    let current = journal
                        .fenced_post(rollback, AllocationResource::Claim)
                        .await?
                        .ok_or_else(custody_lost)?;
                    if current.post != record.post
                        || current
                            .object
                            .as_ref()
                            .is_none_or(|original| original.uid != object.uid)
                    {
                        return Err(custody_lost());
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
            if !journal
                .checkpoint_claim_cleanup(rollback, &record, &next)
                .await?
            {
                return Err(unavailable("Create rollback Claim custody changed"));
            }
            return Ok(None);
        }
        let guard = ClaimRollbackGuard::Cold {
            rollback,
            journal,
            record: &record,
        };
        self.finish_claim_rollback(rollback, &guard, &next, &record.post.name, claim_object)
            .await
    }

    /// Compute-only cleanup of the checkpointed Claim, then fresh complete
    /// Claim, controller and owned-Pod inventories with custody reconfirmed.
    async fn finish_claim_rollback(
        &self,
        rollback: &CreateAllocationRollback,
        guard: &ClaimRollbackGuard<'_>,
        next: &NativePoolCleanup,
        claim_name: &str,
        claim_object: &AllocationObject,
    ) -> Result<Option<CreateAllocationFinality>> {
        if let CleanupObservation::Pending(_) = self.cleanup_compute(next, Some(guard)).await? {
            return Ok(None);
        }
        let Some(claim_list_version) = self.absent_create_claim(claim_name).await? else {
            return Ok(None);
        };
        let member_names: BTreeSet<&str> = std::iter::once(claim_name)
            .chain(
                next.claim
                    .as_ref()
                    .and_then(|claim| claim.sandbox_name.as_deref()),
            )
            .chain(next.members.iter().map(|original| original.name.as_str()))
            .collect();
        let use_watch = self.has_reflector();
        for candidate in member_names {
            if let Some(member) = watch_read::get_opt(&self.members, candidate, use_watch)
                .await
                .map_err(api_error)?
            {
                if member.namespace().as_deref() != Some(self.config.namespace.as_str())
                    || member.name_any() == claim_name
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
                {
                    return Ok(None);
                }
            }
        }
        let controller_list_version = "absent-get".to_owned();
        let CleanupObservation::Absent { pod_list_version } =
            self.observe_cleanup_pods(next).await?
        else {
            return Ok(None);
        };
        if self.absent_create_claim(claim_name).await?.is_none() {
            return Ok(None);
        }
        guard.confirm().await?;
        Ok(Some(CreateAllocationFinality {
            rollback: rollback.clone(),
            controller: None,
            claim: Some(claim_object.clone()),
            claim_list_version: Some(claim_list_version),
            claim_compute_inventory: None,
            claim_cleanup: Some(next.clone()),
            controller_list_version,
            pod_list_version,
        }))
    }

    /// A prepared Create's original Claim was posted by its preparer, so its
    /// cleanup authority is the assigned Claim and the admitted member from
    /// the qualified prepared Home, checkpointed under the original operation.
    /// Seeding that member keeps finality provable after the member is gone.
    pub(in crate::agent_sandbox) async fn finalize_prepared_claim(
        &self,
        rollback: &CreateAllocationRollback,
        member: &NativePoolMember,
        journal: &dyn PreparedClaimRollbackJournal,
    ) -> Result<Option<CreateAllocationFinality>> {
        let invalid = || rejected("prepared Create rollback belongs to another Claim");
        let target = rollback.native_claim.as_deref().ok_or_else(invalid)?;
        let recorded = target.recorded.as_ref().ok_or_else(invalid)?;
        let bound = rollback.original_runtime.as_ref().ok_or_else(invalid)?;
        let (member_name, member_uid) = parse_handle(bound)?;
        let desired = model::claim_for_receipt(&self.config, recorded)?;
        if recorded.request != target.request
            || recorded.name != desired.name_any()
            || recorded.sandbox_name.as_deref() != Some(member_name)
            || member.name != member_name
            || member.uid != member_uid
            || target.request.home.sandbox_id != rollback.allocation.sandbox_id
            || target.request.runtime_generation != rollback.allocation.runtime_generation
        {
            return Err(invalid());
        }
        let prior = journal.prepared_cleanup(rollback).await?;
        let original = prior.clone().unwrap_or_else(|| NativePoolCleanup {
            request: target.request.clone(),
            claim: Some(recorded.clone()),
            members: vec![member.clone()],
        });
        if original.request != target.request
            || original.claim.as_ref().is_none_or(|claim| {
                claim.name != recorded.name
                    || claim.uid != recorded.uid
                    || claim.sandbox_name != recorded.sandbox_name
            })
        {
            return Err(invalid());
        }
        let next = self.plan_cleanup(&original).await?;
        // The checkpoint must name the original bound member before any delete.
        if !next
            .members
            .iter()
            .any(|seen| seen.name == member.name && seen.uid == member.uid)
        {
            return Err(rejected(
                "prepared Create rollback lost its bound native Sandbox",
            ));
        }
        if prior.as_ref() != Some(&next) {
            journal
                .checkpoint_prepared_cleanup(rollback, prior.as_ref(), &next)
                .await?;
            return Ok(None);
        }
        let claim_object = AllocationObject {
            uid: recorded.uid.clone(),
            resource_version: recorded.resource_version.clone(),
        };
        let guard = ClaimRollbackGuard::Prepared {
            rollback,
            journal,
            checkpoint: &next,
        };
        self.finish_claim_rollback(rollback, &guard, &next, &recorded.name, &claim_object)
            .await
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
        if let Some(member) = watch_read::get_opt(&self.members, name, self.has_reflector())
            .await
            .map_err(api_error)?
        {
            if member.namespace().as_deref() != Some(self.config.namespace.as_str())
                || member.name_any() == *name
                || member
                    .metadata
                    .owner_references
                    .iter()
                    .flatten()
                    .any(|owner| owner.kind == "SandboxClaim" && owner.name == *name)
            {
                return Ok(None);
            }
        }
        let controller_list_version = "absent-get".to_owned();
        let CleanupObservation::Absent { pod_list_version } = self
            .observe_cleanup_pods(&NativePoolCleanup {
                request: target.request.clone(),
                claim: None,
                members: Vec::new(),
            })
            .await?
        else {
            return Ok(None);
        };
        let Some(claim_list_version) = self.absent_create_claim(name).await? else {
            return Ok(None);
        };
        ClaimRollbackGuard::Cold {
            rollback,
            journal,
            record,
        }
        .confirm()
        .await?;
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
        if watch_read::get_opt(&self.claims, name, self.has_reflector())
            .await
            .map_err(api_error)?
            .is_some()
        {
            return Ok(None);
        }
        Ok(Some("absent-get".into()))
    }
}
