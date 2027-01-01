//! Non-cloneable proof consumed inside one native adoption/status operation.
use super::*;
use crate::{provider_model::ProviderSandboxRequest, HomeVolumeAttachment};

use crate::{
    native_runtime_proof::{self, NativeRuntimeProof as AdapterRuntimeProof},
    runtime_proof_policy::{
        native_runtime_home_scope, native_runtime_origin_matches, native_runtime_template,
    },
};

pub(crate) struct NativeRuntimeProof(AdapterRuntimeProof);

impl std::ops::Deref for NativeRuntimeProof {
    type Target = AdapterRuntimeProof;

    // formal: no decision — Borrow the original call-local proof for the existing accessors.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl NativeRuntimeProof {
    // formal: blocked — Supply the original serialized request and Home identities to Adapter. | Typed Layer 3 request and Home digest operations | Preserve the request-first resolution and the original proof. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_context_with_routed_home_accepts_only_configured_authority
    pub(crate) fn matches(
        &self,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<bool> {
        self.0.matches_identities(
            || cma_runtime_wire::provider_finality::provider_request_digest(request).map_err(Into::into),
            || home.identity(),
        )
    }
}
impl AgentSandboxClient {
    /// Discover no identity from mutable metadata: the persisted home fixes all
    /// graph names, while the current resources authorize this adoption attempt.
    // formal: blocked — Reuse the verified Home authority and compare the same rendered runtime. | Layer 3 retained Home, provider read and original runtime rendering | Check the authorized Home and match the live member against the same rendered request. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_context_rejects_changed_authority_before_status
    pub(crate) async fn validate_native_request_with_home(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<DynamicObject> {
        let origin = self.native_runtime_home_origin(runtime, home)?;
        let (name, _) = parse_handle(runtime)?;
        let actual = self.pools.prove_native_home(home).await?;
        let desired = self
            .pools
            .runtime_desired_for_member(origin, home, request, name, &actual)?;
        self.matches(&actual, &desired)?;
        Ok(actual)
    }

    // formal: blocked — Read the original Home and use its exact scope and retained runtime name and UID. | Layer 3 typed Home receipt and request validation | Apply the scope check before using the retained name and UID. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_context_with_routed_home_accepts_only_configured_authority
    pub(super) fn native_runtime_home_origin<'a>(
        &self,
        runtime: &RuntimeHandle,
        home: &'a HomeVolumeAttachment,
    ) -> Result<&'a NativePoolHomeOrigin> {
        let (name, uid) = parse_handle(runtime)?;
        home.validate_for(&home.request.sandbox_id)?;
        if !native_runtime_home_scope(
            home.request.policy.is_native_vct(),
            home.request.scope.as_ref().map(|scope| scope.as_str()),
            self.native_home_scope.as_str(),
        ) {
            return Err(rejected("native VCT belongs to another authority"));
        }
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        if !native_runtime_origin_matches(
            origin.claim.sandbox_name.as_deref(),
            &origin.sandbox_uid,
            name,
            uid,
        ) {
            return Err(rejected("native runtime differs from its persisted home"));
        }
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &home.request,
        )?;
        Ok(origin)
    }

    // formal: blocked — Validate the recorded Home before the existing template lookup. | Layer 3 retained Home and provider template read | The original authorized binding supplies the template name. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_context_rejects_changed_authority_before_status
    pub(crate) async fn verify_native_runtime_policy(
        &self,
        runtime: &RuntimeHandle,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        // Validate the same persisted authority before any speculative policy I/O.
        // The graph proof must still confirm this exact origin on live resources.
        let origin = self.native_runtime_home_origin(runtime, home)?;
        self.pools
            .verify_explicit_template_policy(&origin.claim.request.pool)
            .await
    }

    // formal: core — Pass the actual retained-upgrade observation and original template result to the decision. | cma_sandbox_adapter::runtime_proof_policy::native_runtime_template
    pub(crate) fn complete_native_runtime_policy(
        &self,
        home: &HomeVolumeAttachment,
        member: &DynamicObject,
        template_policy: Result<()>,
    ) -> Result<()> {
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        native_runtime_template(
            self.pools.retained_upgrade_policy(member, origin)?,
            template_policy,
        )
    }

    // formal: blocked — Use the verified graph without a prior revision. | Layer 3 retained Home and provider reads | Forward the same Runtime, request and Home for a fresh proof. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_reads_all_four_known_resources_in_one_round
    pub(crate) async fn native_runtime_proof(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<NativeRuntimeProof> {
        self.native_runtime_proof_with_revision(runtime, request, home, None)
            .await
    }

    // formal: blocked — Pass the original Home, Pod and receipt validators into the Adapter observation. | Layer 3 validation, provider reads and retained revision | Preserve the original proof subject and the named read order. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_reads_all_four_known_resources_in_one_round
    pub(crate) async fn native_runtime_proof_with_revision(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        prior: Option<&NativeHomeRevision>,
    ) -> Result<NativeRuntimeProof> {
        let origin = self.native_runtime_home_origin(runtime, home)?;
        let (name, _) = parse_handle(runtime)?;
        native_runtime_proof::prove_native_runtime(
            &self.pods,
            name,
            self.pools.prove_native_home_version(home, prior),
            |member| {
                let desired = self
                    .pools
                    .runtime_desired_for_member(origin, home, request, name, member)?;
                self.matches(member, &desired)
            },
            |member, pod| self.pod_binding_from_opt(member, pod.map_err(api_error)?),
            || cma_runtime_wire::provider_finality::provider_request_digest(request).map_err(Into::into),
            || home.identity(),
        )
        .await
        .map(NativeRuntimeProof)
    }
}
