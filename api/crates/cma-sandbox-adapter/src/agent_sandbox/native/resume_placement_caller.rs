//! Layer 3 Home and provider request authority for native retained placement.
use super::{model, rejected, AgentSandboxClient, NativePoolHomeOrigin, Result};
use crate::{provider_model::ProviderSandboxRequest, provider_request_digest};
use crate::resume_placement::{self as placement, PauseNode, RequestIdentity};
use kube::{api::DynamicObject, ResourceExt};
use serde_json::Value;

#[path = "resume_placement/affinity_caller.rs"]
mod affinity;
pub(super) use affinity::{generation_patch, verify_affinity};
#[cfg(test)]
pub(super) use placement::attachment_name;
pub(super) use placement::AttachmentReader;

// formal: blocked — Resolve the original provider request generation before calculating its exact digest. | Layer 3 provider request identity and canonical digest | Propagate the original typed provider error. | agent_sandbox::pool::native_home_tests::resume_placement_tests::hinted_then_unhinted_resume_recovers_lost_ack_without_inheriting_placement
fn request_identity(request: &ProviderSandboxRequest) -> Result<RequestIdentity> {
    Ok(RequestIdentity::new(
        crate::hosted_deployment::provider_request_identity(request)?.generation,
        provider_request_digest(request)?,
    ))
}

pub(super) struct Placement(placement::Placement);

impl Placement {
    // formal: core — Send the live member and its original Home authority to the retained placement reader. | cma_sandbox_adapter::agent_sandbox::resume_placement::Placement::from_member
    pub(super) fn from_member(
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<Option<Self>> {
        placement::Placement::from_member(
            member,
            origin.claim.request.home.policy.is_native_vct(),
            &origin.sandbox_uid,
            &origin.pvc_uid,
        )
        .map(|value| value.map(Self))
        .map_err(rejected)
    }

    // formal: core — Match the original provider identity against the retained successor. | cma_sandbox_adapter::agent_sandbox::resume_placement::Placement::matches_request
    pub(super) fn for_request(self, request: &ProviderSandboxRequest) -> Result<Option<Self>> {
        Ok(self
            .0
            .matches_request(&request_identity(request)?)
            .then_some(self))
    }

    // formal: core — Apply the preference using Layer 3's existing spec digest and typed refusal. | cma_sandbox_adapter::agent_sandbox::resume_placement::Placement::apply
    pub(super) fn apply(&self, desired: &mut DynamicObject) -> Result<()> {
        self.0.apply(
            desired,
            super::SPEC_ANNOTATION,
            |request| provider_request_digest(request).map_err(Into::into),
            rejected,
        )
    }
}

impl AgentSandboxClient {
    // formal: blocked — Keep the native Home, storage reference, Pod ownership and provider digest seams. | Kubernetes and Layer 3 typed Home | Clear a stale hint first and record only a qualified predecessor Pod. | agent_sandbox::pool::native_home_tests::resume_placement_tests::hinted_then_unhinted_resume_recovers_lost_ack_without_inheriting_placement
    pub(super) async fn capture_pause_node(
        &self,
        member: &DynamicObject,
        request: &ProviderSandboxRequest,
        patch: &mut Value,
    ) -> Result<()> {
        placement::clear_pause_annotation(member, patch);
        if self.resume_attachments.is_none() {
            return Ok(());
        }
        let Some(origin) = member.annotations().get(super::NATIVE_HOME_ANNOTATION) else {
            return Ok(());
        };
        let origin: NativePoolHomeOrigin =
            serde_json::from_str(origin).map_err(|_| rejected("invalid native home origin"))?;
        if !origin.claim.request.home.policy.is_native_vct() {
            return Ok(());
        }
        let name = member.name_any();
        let Some(pod) = placement::observe_pause_pod(&self.pods, &name).await else {
            return Ok(());
        };
        let claim = origin.storage_reference()?;
        let owned = model::owned_pod(&pod, &self.config, &name, &origin.sandbox_uid);
        let Some(node) = placement::pause_pod_node(&pod, owned, &claim) else {
            return Ok(());
        };
        if let Some(observed_at_ms) = placement::unix_millis() {
            PauseNode::new(
                origin.sandbox_uid,
                origin.pvc_uid,
                request_identity(request)?,
                node.to_owned(),
                observed_at_ms,
            )
            .write_annotation(patch)
            .map_err(rejected)?;
        }
        Ok(())
    }

    // formal: blocked — Preserve the optional bounded observation and second freshness sample before installing a preference. | Tokio timeout, kube Api and Layer 3 request identity | A failed or stale observation keeps the ordinary resume path. | agent_sandbox::pool::native_home_tests::resume_placement_tests::hinted_then_unhinted_resume_recovers_lost_ack_without_inheriting_placement
    pub(super) async fn admit_resume_placement(
        &self,
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
        next: &ProviderSandboxRequest,
        desired: &mut DynamicObject,
    ) -> Result<()> {
        let Some(reader) = self.resume_attachments.as_ref() else {
            return Ok(());
        };
        let Some(prior) = PauseNode::candidate(member, &origin.sandbox_uid, &origin.pvc_uid) else {
            return Ok(());
        };
        let attached = async {
            let claim_name = origin.storage_reference()?;
            reader
                .attached_uid(
                    &self.claims,
                    &claim_name,
                    &origin.pvc_uid,
                    &self.config.namespace,
                    &prior,
                )
                .await
                .map_err(super::api_error)
        };
        match tokio::time::timeout(placement::READ_TIMEOUT, attached).await {
            Ok(Ok(Some(attachment_uid))) if prior.fresh() => {
                let placement =
                    placement::Placement::new(prior, request_identity(next)?, attachment_uid);
                if !placement.can_admit(member, rejected)? {
                    return Ok(());
                }
                Placement(placement).apply(desired)?;
                tracing::debug!("native retained resume admitted a prior-node preference");
            }
            Ok(Ok(_)) => (),
            _ => {
                tracing::debug!("native resume placement could not observe the retained attachment")
            }
        }
        Ok(())
    }
}

// formal: blocked — Resolve the original predecessor identity only if the member has a retained placement. | Layer 3 provider digest and Serde | A mismatched predecessor retains the exact typed refusal. | agent_sandbox::pool::native_home_tests::resume_placement_tests::hinted_then_unhinted_resume_recovers_lost_ack_without_inheriting_placement
pub(super) fn verify_predecessor(
    member: &DynamicObject,
    previous: &ProviderSandboxRequest,
) -> Result<()> {
    if let Some(placement) = placement::Placement::from_annotation(member).map_err(rejected)? {
        if !placement.matches_predecessor(&request_identity(previous)?) {
            return Err(rejected(
                "native resume placement differs from predecessor authority",
            ));
        }
    }
    Ok(())
}
