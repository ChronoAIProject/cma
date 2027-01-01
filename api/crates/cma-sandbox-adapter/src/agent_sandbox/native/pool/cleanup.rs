//! Cleanup also covers claims that never reached runtime admission. The caller
//! persists every newly discovered identity before allowing deletion effects.
use crate::{
    native_pool_cleanup::{self, ClaimIdentity, CleanupPlan},
    native_pool_cleanup_policy::{
        cleanup_name_matches, cleanup_plan_bound, cleanup_unique_members, retained_volume_identity,
    },
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::ResourceExt;
use serde::{Deserialize, Serialize};

use super::create_rollback::ClaimRollbackGuard;

pub use crate::native_pool_cleanup::NativePoolMember;

use super::{
    api_error, claims, model, rejected, unavailable, AgentSandboxPools, NativePoolClaim,
    NativePoolClaimRequest, Result,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolCleanup {
    pub request: NativePoolClaimRequest,
    pub claim: Option<NativePoolClaim>,
    pub members: Vec<NativePoolMember>,
}

impl NativePoolCleanup {
    // formal: blocked — Validate the existing request before admitting its exact Claim/member plan. | Typed native request and DNS label validators | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_tests::unknown_claim_cannot_finish_or_touch_another_live_member
    pub fn validate(&self) -> Result<()> {
        self.request.validate()?;
        if self
            .claim
            .as_ref()
            .is_some_and(|claim| claim.request != self.request)
            || !cleanup_plan_bound(self.claim.is_some(), self.members.len())
            || self.members.iter().any(|member| {
                !super::super::model::dns_label(&member.name)
                    || !super::super::model::dns_label(&member.uid)
                    || member
                        .pvc_uid
                        .as_ref()
                        .is_some_and(|v| !super::super::model::dns_label(v))
            })
        {
            return Err(rejected("native cleanup authority is invalid"));
        }
        let names: std::collections::BTreeSet<_> = self.members.iter().map(|m| &m.name).collect();
        if !cleanup_unique_members(self.members.len(), names.len()) {
            return Err(rejected("native cleanup repeats a member name"));
        }
        Ok(())
    }
}

pub(super) type CleanupCause<'a> = native_pool_cleanup::CleanupCause<&'a ClaimRollbackGuard<'a>>;

pub(super) enum CleanupObservation {
    Pending(&'static str),
    Absent { pod_list_version: String },
}

impl CleanupObservation {
    // formal: blocked — Carry the existing Pod witness or its exact temporary failure. | Typed Kubernetes cleanup observation | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_inventory_tests::cleanup_keeps_the_pvc_while_candidate_pod_is_present
    pub(super) fn require_absence(self) -> Result<()> {
        match self {
            Self::Pending(reason) => Err(unavailable(reason)),
            Self::Absent { .. } => Ok(()),
        }
    }
}

impl AgentSandboxPools {
    /// Read-only recovery. Never recreate a claim to discover what to retire.
    // formal: blocked — Supply the original request, desired Claim and typed volume validation to the Adapter read-only plan. | Layer 3 claim and Home types | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_tests::cleanup_refuses_claim_named_member_without_an_owner_reference
    pub async fn plan_cleanup(&self, original: &NativePoolCleanup) -> Result<NativePoolCleanup> {
        original.validate()?;
        let desired = match &original.claim {
            Some(recorded) => model::claim_for_receipt(&self.config, recorded)?,
            None => model::claim(&self.config, &original.request)?,
        };
        if let Some(recorded) = &original.claim {
            if !cleanup_name_matches(&recorded.name, &desired.name_any())
                || !super::super::model::dns_label(&recorded.uid)
            {
                return Err(rejected("native cleanup has an invalid claim identity"));
            }
        }
        let planned = native_pool_cleanup::plan_cleanup(
            &self.claims,
            &desired.name_any(),
            &self.volumes,
            CleanupPlan {
                claim: original.claim.clone(),
                members: original.members.clone(),
            },
            original.request.home.policy.is_native_vct(),
            |actual| {
                claims::verify_claim(actual, &desired)?;
                claims::receipt(&original.request, actual)
            },
            |claim: &NativePoolClaim| ClaimIdentity {
                uid: &claim.uid,
                member: claim.sandbox_name.as_deref(),
            },
            |claim| async move {
                let observed = self.cleanup_members(&claim).await?;
                Ok((claim, observed))
            },
            |volume, claim, member, uid| {
                self.volume_candidate(volume, &cleanup_origin(claim, member, uid), false)
            },
        )
        .await?;
        let next = NativePoolCleanup {
            request: original.request.clone(),
            claim: planned.claim,
            members: planned.members,
        };
        next.validate()?;
        Ok(next)
    }

    /// Call only with a durable plan. Pending GC or an unrecorded member causes
    /// a retry; successful return proves claim, owned Sandbox and Pod absence.
    // formal: blocked — Dispatch existing reclamation cleanup under the original plan. | Layer 3 provider custody | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_tests::unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc
    pub async fn cleanup(&self, original: &NativePoolCleanup) -> Result<()> {
        self.cleanup_home(original, CleanupCause::Reclamation).await
    }

    // formal: blocked — Require parent and Pod absence before the original volume cleanup. | Native provider inventories | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_inventory_tests::cleanup_requires_successful_pod_read_before_deleting_pvc
    pub(super) async fn cleanup_home(
        &self,
        original: &NativePoolCleanup,
        cause: CleanupCause<'_>,
    ) -> Result<()> {
        if let Some(reason) = self.cleanup_parents(original, cause).await? {
            return Err(unavailable(reason));
        }
        self.observe_cleanup_pods(original)
            .await?
            .require_absence()?;
        self.cleanup_owned_volumes(original).await
    }

    // formal: blocked — Bind the original persisted plan and rollback guard to the Adapter provider writes. | Original journal and Claim types | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_tests::unadmitted_cleanup_records_member_before_delete_and_waits_for_orphan_pods_before_pvc
    pub(super) async fn cleanup_parents(
        &self,
        original: &NativePoolCleanup,
        cause: CleanupCause<'_>,
    ) -> Result<Option<&'static str>> {
        native_pool_cleanup::cleanup_parents(
            &self.members,
            original,
            original.claim.as_ref(),
            &original.members,
            cause,
            || self.plan_cleanup(original),
            cleanup_plan_matches,
            |member: &NativePoolMember| async move {
                crate::retiring_pod::stop_retiring_pod(
                    &self.pods,
                    &self.config.namespace,
                    &member.name,
                    &member.uid,
                )
                .await
                .map_err(super::v2_cleanup::retiring_pod_error)
            },
            |claim, guard| self.delete_claim_after_confirmation(claim, guard),
            |actual, claim| self.cleanup_member(actual, claim),
            |guard| guard.confirm(),
            async {
                let desired = match &original.claim {
                    Some(recorded) => model::claim_for_receipt(&self.config, recorded)?,
                    None => model::claim(&self.config, &original.request)?,
                };
                Ok(self
                    .claims
                    .get_opt(&desired.name_any())
                    .await
                    .map_err(api_error)?
                    .is_some())
            },
            |claim| async move { Ok(self.cleanup_members(claim).await?.len()) },
        )
        .await
    }

    // formal: blocked — Supply the exact native, retained and owned Home validators. | Layer 3 opaque Home origin and PVC compatibility types | Preserve the existing observed values and order. | agent_sandbox::native::pool::cleanup_tests::historical_pvc_replacement_survives_before_the_read_and_before_the_delete
    async fn cleanup_owned_volumes(&self, original: &NativePoolCleanup) -> Result<()> {
        native_pool_cleanup::cleanup_owned_volumes(
            &self.volumes,
            original.request.home.policy.is_native_vct(),
            original.claim.as_ref(),
            &original.members,
            |volume, claim, member, uid| {
                self.validate_native_volume(volume, &cleanup_origin(claim, member, uid))
            },
            |volume, claim, member| {
                self.validate_retained_cleanup_volume(original, volume, claim, member)
            },
            |volume, claim, member, uid| {
                self.volume_candidate(volume, &cleanup_origin(claim, member, uid), false)
            },
        )
        .await
    }

    // formal: blocked — Decode and qualify the original persisted Home authority without releasing it. | Original typed origin and Kubernetes PVC | Preserve exact Claim, member and PVC identity. | agent_sandbox::native::pool::cleanup_tests::historical_pvc_replacement_survives_before_the_read_and_before_the_delete
    fn validate_retained_cleanup_volume(
        &self,
        original: &NativePoolCleanup,
        volume: &PersistentVolumeClaim,
        claim: &NativePoolClaim,
        member: &NativePoolMember,
    ) -> Result<()> {
        let origin: super::NativePoolHomeOrigin = volume
            .annotations()
            .get(super::NATIVE_HOME_ANNOTATION)
            .and_then(|value| serde_json::from_str(value).ok())
            .ok_or_else(|| rejected("native cleanup volume lost its origin"))?;
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &original.request.home,
        )?;
        if !retained_volume_identity(
            (
                &origin.claim.uid,
                &origin.sandbox_uid,
                volume.metadata.uid.as_deref(),
            ),
            (&claim.uid, &member.uid, &origin.pvc_uid),
        ) {
            return Err(rejected("native cleanup volume changed identity"));
        }
        Ok(())
    }
}

// formal: blocked — Compare the two original typed cleanup plans. | Layer 3 Claim, member and Home request equality | Require the same request, optional Claim and ordered members at both replan gates. | agent_sandbox::native::pool::cleanup::tests::cleanup_plan_comparison_keeps_each_original_part
fn cleanup_plan_matches(observed: &NativePoolCleanup, retained: &NativePoolCleanup) -> bool {
    observed == retained
}

#[cfg(test)]
mod tests {
    use super::super::{fixture::Fixture, home_tests::assigned};
    use super::*;

    #[tokio::test]
    async fn cleanup_plan_comparison_keeps_each_original_part() {
        let fixture = Fixture::new().await;
        let claim = assigned(&fixture).await;
        let original = NativePoolCleanup {
            request: claim.request.clone(),
            claim: Some(claim),
            members: vec![NativePoolMember {
                name: "member".into(),
                uid: "member-uid".into(),
                pvc_uid: None,
            }],
        };
        assert!(original.validate().is_ok());
        assert!(cleanup_plan_matches(&original, &original));
        let mut changed = original.clone();
        changed.request.runtime_generation += 1;
        assert!(!cleanup_plan_matches(&changed, &original));
        let mut changed = original.clone();
        changed.claim.as_mut().unwrap().uid = "other".into();
        assert!(!cleanup_plan_matches(&changed, &original));
        let mut changed = original.clone();
        changed.members[0].pvc_uid = Some("pvc-uid".into());
        assert!(!cleanup_plan_matches(&changed, &original));
        let mut duplicate = original.clone();
        let mut member = duplicate.members[0].clone();
        member.uid = "second-uid".into();
        duplicate.members.push(member);
        assert!(
            matches!(duplicate.validate(), Err(cma_sandbox_contract::error::AdapterError::Rejected(reason))
            if reason == "native cleanup repeats a member name")
        );
    }
}

// formal: no decision — Carry the exact captured provider identifiers in the typed native Home origin.
fn cleanup_origin(
    claim: &NativePoolClaim,
    member: &NativePoolMember,
    uid: &str,
) -> super::NativePoolHomeOrigin {
    let mut assigned = claim.clone();
    assigned.sandbox_name = Some(member.name.clone());
    super::NativePoolHomeOrigin {
        claim: assigned,
        sandbox_uid: member.uid.clone(),
        pvc_uid: uid.to_owned(),
    }
}
