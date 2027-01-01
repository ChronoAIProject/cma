//! Provider finality for an aborted native Warm Pool Claim.

use cma_runtime_wire::{agent_sandbox::model::dns_label, provider_finality::digest};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Api, ResourceExt};

use super::{
    retiring_pod::{foreground_delete_params, RetiringPodError},
    v2_cleanup_observations::{
        foreground_delete_params_pvc, merge_uid, owner_ref_uid, owner_ref_uid_pvc, require_uid,
        require_uid_pvc,
    },
    v2_cleanup_policy::{
        aborted_claim_identity_matches, aborted_cleanup_action, aborted_conflicting_member,
        aborted_delete_action, aborted_member_matches, aborted_pod_matches, aborted_pvc_matches,
        aborted_pvc_needs_delete, aborted_unlinked_descendants, aborted_value_matches,
        aborted_volume_observation_matches, optional_uid_matches, retirement_ownership_route,
        AbortedCheckpointFields, AbortedCleanupAction, AbortedDeleteAction,
    },
    OWNER_LABEL,
};
use crate::NATIVE_POOL_API_VERSION;

const SANDBOX_API_VERSION: &str = "agents.x-k8s.io/v1beta1";
const CLAIM_KEY_ANNOTATION: &str = "cma/pool-claim-key";
const DIGEST_ANNOTATION: &str = "cma/native-pool-config";

pub use super::v2_cleanup_policy::RetirementOwnership;

// formal: blocked — Match the original provider retirement object. | Kubernetes metadata and labels | Supply exact namespace, deployment, UID, kind and digest to the ordered rule. | native_v2_cleanup::retirement_ownership_preserves_refusal_precedence
pub fn retirement_ownership(
    object: &DynamicObject,
    namespace: &str,
    deployment: &str,
    expected_uid: Option<&str>,
    expected_kind: &str,
    digest: &str,
) -> RetirementOwnership {
    retirement_ownership_route(
        object.metadata.namespace.as_deref(),
        object.labels().get(OWNER_LABEL).map(String::as_str),
        namespace,
        deployment,
        object.metadata.uid.as_deref(),
        expected_uid,
        object.types.as_ref().map(|types| types.kind.as_str()),
        expected_kind,
        object
            .annotations()
            .get(DIGEST_ANNOTATION)
            .map(String::as_str),
        digest,
    )
}

pub enum AbortedClaimError {
    Provider(kube::Error),
    Rejected(String),
    Unavailable(&'static str),
    RetiringPod(RetiringPodError),
}

pub struct NativeV2Cleanup<'a> {
    pub claims: &'a Api<DynamicObject>,
    pub members: &'a Api<DynamicObject>,
    pub pods: &'a Api<DynamicObject>,
    pub volumes: &'a Api<PersistentVolumeClaim>,
    pub namespace: &'a str,
    pub deployment: &'a str,
}

/// Durable identity checkpoint recorded BEFORE deleting an aborted Claim so a
/// subsequent 404 cannot lose the assigned Sandbox, Pod, or PVC identities.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AbortedClaimCheckpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pvc_uid: Option<String>,
}

/// The `PoolClaimCleanup` outbox worker requires this proof of provider object absence
/// before deleting the claim lease and decrementing `active_claims`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbortedClaimAbsence {
    /// Confirmed 404 on `SandboxClaim` and every checkpointed descendant (`Sandbox`, `Pod`, `PVC`).
    ConfirmedAbsent { observed_claim_uid: Option<String> },
    /// `Foreground` deletion issued or still terminating; caller MUST retry and NOT decrement.
    StillTerminating,
    /// Caller MUST durably persist this checkpoint BEFORE re-invoking deletion.
    NeedsCheckpoint(AbortedClaimCheckpoint),
}

impl NativeV2Cleanup<'_> {
    /// Checkpoint Claim/descendant identities before DELETE and prove physical
    /// absence of Claim, original Sandbox, Pod, and PVC without LIST calls.
    // formal: blocked — Keep exact Claim and descendant checkpoints before every native delete. | Kubernetes named GET and DELETE, retained receipt and provider status | Preserve qualification order, no-LIST reads, the fenced delete and every original terminating or absent result. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
    pub async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        recorded: &AbortedClaimCheckpoint,
    ) -> Result<AbortedClaimAbsence, AbortedClaimError> {
        if !dns_label(claim_name) || !digest(expected_claim_key) {
            return Err(AbortedClaimError::Rejected(
                "invalid aborted claim cleanup parameters".into(),
            ));
        }
        if let Some(name) = recorded.sandbox_name.as_deref() {
            if !dns_label(name) {
                return Err(AbortedClaimError::Rejected(
                    "invalid sandbox_name in aborted claim checkpoint".into(),
                ));
            }
        }
        let mut next = recorded.clone();

        if let Some(claim) = self
            .claims
            .get_opt(claim_name)
            .await
            .map_err(AbortedClaimError::Provider)?
        {
            if !aborted_claim_identity_matches(
                claim.metadata.namespace.as_deref(),
                claim.labels().get(OWNER_LABEL).map(String::as_str),
                claim
                    .annotations()
                    .get(CLAIM_KEY_ANNOTATION)
                    .map(String::as_str),
                self.namespace,
                self.deployment,
                expected_claim_key,
            ) {
                return Err(AbortedClaimError::Rejected(
                    "aborted claim cleanup refused: foreign or mismatched claim key".into(),
                ));
            }
            let claim_uid = require_uid(&claim, "SandboxClaim")?;
            merge_uid(&mut next.claim_uid, &claim_uid, "SandboxClaim")?;
            let observed_sbx = claim
                .data
                .pointer("/status/sandbox/name")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty());
            if let Some(sbx) = observed_sbx {
                if !dns_label(sbx) {
                    return Err(AbortedClaimError::Rejected(
                        "invalid assigned Sandbox name on aborted Claim".into(),
                    ));
                }
                if !optional_uid_matches(next.sandbox_name.as_deref(), sbx) {
                    return Err(AbortedClaimError::Rejected(
                        "aborted claim cleanup refused: assigned Sandbox name changed".into(),
                    ));
                }
                next.sandbox_name = Some(sbx.to_owned());
            }
            if let Some(sbx) = next.sandbox_name.clone() {
                self.observe_descendants_for_checkpoint(claim_name, &claim_uid, &sbx, &mut next)
                    .await?;
            } else {
                // Before status.sandbox.name is published, discover any cold or warm
                // member owned by this exact Claim UID and checkpoint it BEFORE DELETE.
                self.discover_member_by_claim_uid(claim_name, &claim_uid, &mut next)
                    .await?;
            }
            // Persist newly discovered Claim/descendant identities BEFORE issuing DELETE.
            match aborted_cleanup_action(
                checkpoint_fields(recorded),
                checkpoint_fields(&next),
                claim.metadata.deletion_timestamp.is_none(),
            ) {
                AbortedCleanupAction::Checkpoint => {
                    return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                }
                AbortedCleanupAction::Delete => {
                    let params =
                        foreground_delete_params(&claim).map_err(AbortedClaimError::RetiringPod)?;
                    if delete_still_pending(
                        self.claims.delete(claim_name, &params).await,
                        "Kubernetes precondition failed deleting aborted claim; retry",
                    )? {
                        return Ok(AbortedClaimAbsence::StillTerminating);
                    }
                }
                AbortedCleanupAction::Wait => return Ok(AbortedClaimAbsence::StillTerminating),
            }
        }

        // If Claim vanished before status.sandbox.name was published, check by Claim UID
        // for any warm member owned by that exact Claim before falling back to claim_name.
        if next.sandbox_name.is_none() {
            if let Some(claim_uid) = next.claim_uid.clone() {
                self.discover_member_by_claim_uid(claim_name, &claim_uid, &mut next)
                    .await?;
                if let AbortedCleanupAction::Checkpoint = aborted_cleanup_action(
                    checkpoint_fields(recorded),
                    checkpoint_fields(&next),
                    false,
                ) {
                    return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                }
            }
        }

        let target_sbx = next
            .sandbox_name
            .clone()
            .unwrap_or_else(|| claim_name.to_owned());
        let target_sbx = target_sbx.as_str();
        if !dns_label(target_sbx) {
            return Err(AbortedClaimError::Rejected(
                "invalid target Sandbox name for claim cleanup".into(),
            ));
        }
        let volume_name = format!("home-{target_sbx}");
        let (member_res, pod_res, volume_res) = tokio::join!(
            self.members.get_opt(target_sbx),
            self.pods.get_opt(target_sbx),
            self.volumes.get_opt(&volume_name)
        );
        let member = member_res.map_err(AbortedClaimError::Provider)?;
        let pod = pod_res.map_err(AbortedClaimError::Provider)?;
        let volume = volume_res.map_err(AbortedClaimError::Provider)?;

        let mut active_member_uid = next.sandbox_uid.clone();
        let mut conflicting_member = false;
        if let Some(member) = member {
            let member_uid = require_uid(&member, "Sandbox")?;
            let owner_uid =
                owner_ref_uid(&member, NATIVE_POOL_API_VERSION, "SandboxClaim", claim_name);
            let qualified = aborted_member_matches(
                next.sandbox_uid.as_deref(),
                &member_uid,
                next.claim_uid.as_deref(),
                owner_uid,
            );
            conflicting_member = aborted_conflicting_member(next.sandbox_uid.as_deref(), qualified);
            if qualified {
                if let (Some(_), Some(uid)) = (next.claim_uid.as_ref(), owner_uid) {
                    merge_uid(&mut next.claim_uid, uid, "SandboxClaim")?;
                }
                if next.sandbox_name.is_none() {
                    next.sandbox_name = Some(target_sbx.to_owned());
                }
                if next.sandbox_uid.is_none() {
                    next.sandbox_uid = Some(member_uid.clone());
                }
                active_member_uid = Some(member_uid.clone());
                if let Some(vol) = volume.as_ref() {
                    let pvc_uid = require_uid_pvc(vol)?;
                    if aborted_volume_observation_matches(
                        owner_ref_uid_pvc(vol, SANDBOX_API_VERSION, "Sandbox", target_sbx),
                        &member_uid,
                        next.pvc_uid.as_deref(),
                        &pvc_uid,
                    ) {
                        merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
                    }
                }
                match aborted_cleanup_action(
                    checkpoint_fields(recorded),
                    checkpoint_fields(&next),
                    member.metadata.deletion_timestamp.is_none(),
                ) {
                    AbortedCleanupAction::Checkpoint => {
                        return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                    }
                    AbortedCleanupAction::Delete => {
                        let params = foreground_delete_params(&member)
                            .map_err(AbortedClaimError::RetiringPod)?;
                        if delete_still_pending(
                            self.members.delete(target_sbx, &params).await,
                            "Kubernetes precondition failed deleting aborted Sandbox",
                        )? {
                            return Ok(AbortedClaimAbsence::StillTerminating);
                        }
                    }
                    AbortedCleanupAction::Wait => return Ok(AbortedClaimAbsence::StillTerminating),
                }
            }
        }

        let pod_owner = pod
            .as_ref()
            .map(|pod| owner_ref_uid(pod, SANDBOX_API_VERSION, "Sandbox", target_sbx));
        let volume_owner = volume
            .as_ref()
            .map(|volume| owner_ref_uid_pvc(volume, SANDBOX_API_VERSION, "Sandbox", target_sbx));
        if aborted_unlinked_descendants(
            active_member_uid.as_deref(),
            next.pvc_uid.as_deref(),
            pod_owner,
            volume_owner,
        ) {
            let reason = if conflicting_member {
                "aborted claim cleanup cannot establish custody while a conflicting Sandbox exists"
            } else {
                "aborted claim cleanup cannot establish custody of an unlinked Pod or PVC"
            };
            return Err(AbortedClaimError::Unavailable(reason));
        }

        if let Some(pod) = &pod {
            if let Some(Some(owner_uid)) = pod_owner {
                if aborted_pod_matches(active_member_uid.as_deref(), owner_uid) {
                    match aborted_cleanup_action(
                        checkpoint_fields(recorded),
                        checkpoint_fields(&next),
                        pod.metadata.deletion_timestamp.is_none(),
                    ) {
                        AbortedCleanupAction::Checkpoint => {
                            return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                        }
                        AbortedCleanupAction::Delete => {
                            let params = foreground_delete_params(pod)
                                .map_err(AbortedClaimError::RetiringPod)?;
                            if delete_still_pending(
                                self.pods.delete(target_sbx, &params).await,
                                "Kubernetes precondition failed deleting aborted Pod",
                            )? {
                                return Ok(AbortedClaimAbsence::StillTerminating);
                            }
                        }
                        AbortedCleanupAction::Wait => {
                            return Ok(AbortedClaimAbsence::StillTerminating)
                        }
                    }
                }
            }
        }

        if let Some(volume) = &volume {
            let vol_uid = require_uid_pvc(volume)?;
            let owner_uid = volume_owner.flatten();
            if aborted_pvc_matches(
                next.pvc_uid.as_deref(),
                &vol_uid,
                active_member_uid.as_deref(),
                owner_uid,
            ) {
                if next.pvc_uid.is_none() {
                    next.pvc_uid = Some(vol_uid);
                }
                // Only a detached original PVC can be deleted directly. A filtered
                // owner lookup can omit a live owner of another name or kind.
                let owner_count = volume
                    .metadata
                    .owner_references
                    .as_deref()
                    .unwrap_or_default()
                    .len();
                match aborted_cleanup_action(
                    checkpoint_fields(recorded),
                    checkpoint_fields(&next),
                    aborted_pvc_needs_delete(
                        owner_count,
                        volume.metadata.deletion_timestamp.is_some(),
                    ),
                ) {
                    AbortedCleanupAction::Checkpoint => {
                        return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                    }
                    AbortedCleanupAction::Delete => {
                        let params = foreground_delete_params_pvc(volume)?;
                        if delete_still_pending(
                            self.volumes.delete(&volume_name, &params).await,
                            "Kubernetes precondition failed deleting aborted PVC",
                        )? {
                            return Ok(AbortedClaimAbsence::StillTerminating);
                        }
                    }
                    AbortedCleanupAction::Wait => return Ok(AbortedClaimAbsence::StillTerminating),
                }
            }
        }

        if conflicting_member {
            return Err(AbortedClaimError::Unavailable(
                "aborted claim cleanup cannot establish custody while a conflicting Sandbox exists",
            ));
        }
        Ok(AbortedClaimAbsence::ConfirmedAbsent {
            observed_claim_uid: next.claim_uid,
        })
    }

    // formal: blocked — Read the original cold-member name and qualify its exact Claim owner. | Kubernetes named GET and owner references | Capture descendants only for the original Claim without a LIST. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
    async fn discover_member_by_claim_uid(
        &self,
        claim_name: &str,
        claim_uid: &str,
        next: &mut AbortedClaimCheckpoint,
    ) -> Result<(), AbortedClaimError> {
        // Direct cold-member check without issuing any Sandbox LIST call.
        // Warm members not yet published in status.sandbox.name are collected by
        // Kubernetes GC before the Foreground-deleted SandboxClaim disappears.
        if let Some(member) = self
            .members
            .get_opt(claim_name)
            .await
            .map_err(AbortedClaimError::Provider)?
        {
            if aborted_value_matches(
                owner_ref_uid(&member, NATIVE_POOL_API_VERSION, "SandboxClaim", claim_name),
                claim_uid,
            ) {
                next.sandbox_name = Some(claim_name.to_owned());
                return self
                    .observe_descendants_for_checkpoint(claim_name, claim_uid, claim_name, next)
                    .await;
            }
        }
        Ok(())
    }

    // formal: blocked — Observe the exact named member and PVC before checkpointing their identities. | Parallel Kubernetes GETs and owner references | Registry order stays member before PVC errors, and only a named original owner can extend custody. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
    async fn observe_descendants_for_checkpoint(
        &self,
        claim_name: &str,
        claim_uid: &str,
        sbx: &str,
        next: &mut AbortedClaimCheckpoint,
    ) -> Result<(), AbortedClaimError> {
        let volume_name = format!("home-{sbx}");
        let (member_res, volume_res) = tokio::join!(
            self.members.get_opt(sbx),
            self.volumes.get_opt(&volume_name)
        );
        let member = member_res.map_err(AbortedClaimError::Provider)?;
        let volume = volume_res.map_err(AbortedClaimError::Provider)?;
        if let Some(member) = member {
            if aborted_value_matches(
                owner_ref_uid(&member, NATIVE_POOL_API_VERSION, "SandboxClaim", claim_name),
                claim_uid,
            ) {
                let member_uid = require_uid(&member, "Sandbox")?;
                merge_uid(&mut next.sandbox_uid, &member_uid, "Sandbox")?;
                if let Some(vol) = volume {
                    if aborted_value_matches(
                        owner_ref_uid_pvc(&vol, SANDBOX_API_VERSION, "Sandbox", sbx),
                        &member_uid,
                    ) {
                        let pvc_uid = require_uid_pvc(&vol)?;
                        merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
                    }
                }
            }
        } else if let (Some(vol), Some(expected_sbx_uid)) = (volume, next.sandbox_uid.as_deref()) {
            if aborted_value_matches(
                owner_ref_uid_pvc(&vol, SANDBOX_API_VERSION, "Sandbox", sbx),
                expected_sbx_uid,
            ) {
                let pvc_uid = require_uid_pvc(&vol)?;
                merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
            }
        }
        Ok(())
    }
}

// formal: no decision — Borrow all four retained checkpoint fields without transformation.
fn checkpoint_fields(checkpoint: &AbortedClaimCheckpoint) -> AbortedCheckpointFields<'_> {
    AbortedCheckpointFields {
        claim: checkpoint.claim_uid.as_deref(),
        member_name: checkpoint.sandbox_name.as_deref(),
        member_uid: checkpoint.sandbox_uid.as_deref(),
        volume: checkpoint.pvc_uid.as_deref(),
    }
}

// formal: blocked — Apply the aborted DELETE disposition to the exact Kubernetes result. | Kubernetes result and API status | Preserve the typed provider error, return the original retry reason, and continue only on 404. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
fn delete_still_pending<T>(
    result: kube::Result<T>,
    retry_reason: &'static str,
) -> Result<bool, AbortedClaimError> {
    let code = match &result {
        Err(kube::Error::Api(error)) => Some(error.code),
        _ => None,
    };
    match aborted_delete_action(result.is_ok(), code) {
        AbortedDeleteAction::Wait => Ok(true),
        AbortedDeleteAction::Absent => Ok(false),
        AbortedDeleteAction::Retry => Err(AbortedClaimError::Unavailable(retry_reason)),
        AbortedDeleteAction::ProviderError => {
            result.map(|_| true).map_err(AbortedClaimError::Provider)
        }
    }
}
