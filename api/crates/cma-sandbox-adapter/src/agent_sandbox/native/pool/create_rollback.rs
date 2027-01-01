use crate::{
    native_claim_rollback::{self, ClaimFinalityVersions},
    native_claim_rollback_policy::{
        claim_rollback_has_member, claim_rollback_refusal_matches, claim_rollback_subject_matches,
    },
};

use kube::ResourceExt;

use super::{
    claims, cleanup::CleanupObservation, model, rejected, unavailable, AgentSandboxPools,
    NativePoolClaim, NativePoolCleanup, NativePoolMember, Result,
};
use super::super::{allocation_dispatch, parse_handle};
use crate::create_allocation::{
    AllocationObject, AllocationResource, AllocationRollbackJournal, CreateAllocationClaim,
    CreateAllocationFinality, CreateAllocationRollback, PreparedClaimRollbackJournal,
    RecordedAllocationPost,
};
use cma_runtime_wire::home_volume::HomeVolumeScope;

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
    // formal: blocked — Reconfirm the exact current stored cold or prepared journal. | Layer 3 rollback journal and typed checkpoint | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::journaled_claim_replays_lost_delete_and_waits_for_original_member_pods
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
    // formal: blocked — Bind the original cold send and persist a changed checkpoint before any cleanup. | Original cold journal, native Claim type and Adapter provider reads | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::journaled_claim_replays_lost_delete_and_waits_for_original_member_pods
    pub(in crate::agent_sandbox::native) async fn finalize_create_claim(
        &self,
        rollback: &CreateAllocationRollback,
        target: &CreateAllocationClaim,
        journal: &dyn AllocationRollbackJournal,
        home_scope: &HomeVolumeScope,
        mut record: RecordedAllocationPost,
        bound_runtime: Option<&cma_runtime_wire::runtime::RuntimeHandle>,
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
        let fresh = native_claim_rollback::read_original_claim(
            &self.claims,
            &record.post.name,
            |mut actual| {
                let record = &record;
                async move {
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
                    Ok((claim, current))
                }
            },
        )
        .await?;
        let fresh_claim = fresh.map(|(claim, current)| {
            record = current;
            claim
        });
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
                let identities: Vec<_> = next
                    .members
                    .iter()
                    .map(|member| (member.name.as_str(), member.uid.as_str()))
                    .collect();
                !claim_rollback_has_member(&identities, name, Some(uid))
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
    // formal: blocked — Supply the original exact provider absence and guard callbacks. | Layer 3 cleanup and retained custody | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::journaled_claim_replays_lost_delete_and_waits_for_original_member_pods
    async fn finish_claim_rollback(
        &self,
        rollback: &CreateAllocationRollback,
        guard: &ClaimRollbackGuard<'_>,
        next: &NativePoolCleanup,
        claim_name: &str,
        claim_object: &AllocationObject,
    ) -> Result<Option<CreateAllocationFinality>> {
        let versions = native_claim_rollback::finish_claim_rollback(
            &self.claims,
            &self.members,
            &self.config.namespace,
            claim_name,
            &claim_object.uid,
            next.claim
                .as_ref()
                .and_then(|claim| claim.sandbox_name.as_deref()),
            &next.members,
            self.cleanup_parents(next, super::cleanup::CleanupCause::CreateRollback(guard)),
            async {
                Ok(match self.observe_cleanup_pods(next).await? {
                    CleanupObservation::Absent { pod_list_version } => Some(pod_list_version),
                    CleanupObservation::Pending(_) => None,
                })
            },
            guard.confirm(),
        )
        .await?;
        Ok(versions.map(|versions| {
            claim_finality(
                rollback,
                Some(claim_object.clone()),
                Some(next.clone()),
                versions,
            )
        }))
    }

    /// A prepared Create's original Claim was posted by its preparer, so its
    /// cleanup authority is the assigned Claim and the admitted member from
    /// the qualified prepared Home, checkpointed under the original operation.
    /// Seeding that member keeps finality provable after the member is gone.
    // formal: blocked — Bind prepared cleanup to the original member and checkpoint comparison before provider deletion. | Prepared journal and typed Home authority | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::prepared_rollback_checkpoints_the_exact_member_before_provider_delete
    pub(in crate::agent_sandbox::native) async fn finalize_prepared_claim(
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
            || !claim_rollback_subject_matches(
                (
                    &target.request.home.sandbox_id,
                    target.request.runtime_generation,
                ),
                (
                    &rollback.allocation.sandbox_id,
                    rollback.allocation.runtime_generation,
                ),
            )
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
        let identities: Vec<_> = next
            .members
            .iter()
            .map(|seen| (seen.name.as_str(), seen.uid.as_str()))
            .collect();
        if !claim_rollback_has_member(&identities, &member.name, Some(&member.uid)) {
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

    // formal: blocked — Require no original Claim, receipt or runtime before verifying the exact refused allocation. | Layer 3 journal and Adapter provider reads | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::refused_claim_rollback_rejects_a_recorded_identity_without_provider_reads
    async fn finalize_refused_claim(
        &self,
        rollback: &CreateAllocationRollback,
        target: &CreateAllocationClaim,
        journal: &dyn AllocationRollbackJournal,
        record: &RecordedAllocationPost,
        bound_runtime: Option<&cma_runtime_wire::runtime::RuntimeHandle>,
    ) -> Result<Option<CreateAllocationFinality>> {
        // A refusal establishes that this journaled Claim POST created nothing.
        // A separate Sandbox send or a pre-existing object still needs its own proof.
        if !claim_rollback_refusal_matches(
            record.object.is_some(),
            target.recorded.is_some(),
            bound_runtime.is_some(),
        ) {
            return Err(rejected("refused Create has a native Claim identity"));
        }
        let guard = ClaimRollbackGuard::Cold {
            rollback,
            journal,
            record,
        };
        let versions = native_claim_rollback::finish_refused_claim(
            &self.claims,
            &self.members,
            &self.pods,
            &self.config.namespace,
            &record.post.name,
            guard.confirm(),
        )
        .await?;
        Ok(versions.map(|versions| claim_finality(rollback, None, None, versions)))
    }

    // formal: blocked — Qualify the original typed allocation and Claim request before provider reads. | Layer 3 allocation scope and canonical request digest | Preserve the original effect order and authority. | agent_sandbox::native::pool::cleanup_tests::journaled_claim_replays_lost_delete_and_waits_for_original_member_pods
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
            || !claim_rollback_subject_matches(
                (
                    &target.request.home.sandbox_id,
                    target.request.runtime_generation,
                ),
                (
                    &rollback.allocation.sandbox_id,
                    rollback.allocation.runtime_generation,
                ),
            )
        {
            return Err(rejected(
                "Create rollback Claim belongs to another provider allocation",
            ));
        }
        Ok(())
    }
}

// formal: no decision — Keep exactly the original Claim and provider observation fields in the typed receipt.
fn claim_finality(
    rollback: &CreateAllocationRollback,
    claim: Option<AllocationObject>,
    cleanup: Option<NativePoolCleanup>,
    versions: ClaimFinalityVersions,
) -> CreateAllocationFinality {
    CreateAllocationFinality {
        rollback: rollback.clone(),
        controller: None,
        claim,
        claim_list_version: Some(versions.claim),
        claim_compute_inventory: None,
        claim_cleanup: cleanup,
        controller_list_version: versions.controller,
        pod_list_version: versions.pods,
    }
}
