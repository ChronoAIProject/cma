//! Layer 3 typed authority and error ports for native Runtime assignment.
use crate::{
    assignment::{self},
    assignment_policy::{assignment_authority, assignment_label_matches},
};
use kube::ResourceExt;

use super::{rejected, AgentSandboxClient, PodBinding};
use cma_runtime_wire::{
    runtime::RuntimeHandle,
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
};
use cma_sandbox_contract::error::Result;

pub(super) use assignment::ASSIGN_TIMEOUT;

impl AgentSandboxClient {
    /// The caller must validate and adopt the claim, immutable template and PVC first.
    /// The original request is safe to retry after a lost exec response while this Pod lives.
    // formal: blocked — Bind assignment delivery to the original Layer 3 authority and request. | Adapter transport and typed Sandbox handle | Validate before the original deadline and delivery. | assignment::tests::exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races
    pub async fn assign_runtime(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapReceipt> {
        self.validate_assignment(runtime, expected, request)?;
        assignment::assign_runtime(
            || self.assignment_identity(runtime, expected, request),
            self.deliver_assignment(&expected.pod_name, request),
        )
        .await
    }

    // formal: blocked — Validate the original receipt before sending staging startup confirmation. | Runtime Wire receipt validation and Adapter delivery | Preserve the receipt, request, binding and send order. | agent_sandbox::native::assignment::tests::staging_startup_confirmation_refuses_foreign_receipt_before_provider_reads
    pub(crate) async fn confirm_staging_startup_failure(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        bootstrap: RuntimeBootstrapRequest,
        receipt: &RuntimeBootstrapReceipt,
    ) -> Result<()> {
        receipt.validate_for(&bootstrap)?;
        self.validate_assignment(runtime, expected, &bootstrap)?;
        assignment::confirm_staging_startup_failure(
            expected,
            bootstrap,
            self.pod_binding(runtime),
            async |bootstrap| {
                self.deliver_assignment(&expected.pod_name, &bootstrap)
                    .await
            },
        )
        .await
    }

    // formal: blocked — Present the request validation and exact retained identities to the proof. | Runtime Wire request, handle parser and existing token derivation | Preserve all four authority matches before I/O. | agent_sandbox::native::assignment::tests::exec_requires_matching_local_and_kubernetes_authority_before_sending_credentials
    pub(super) fn validate_assignment(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<()> {
        request.validate()?;
        let (name, uid) = super::parse_handle(runtime)?;
        if !assignment_authority(
            (
                &expected.sandbox_name,
                &expected.sandbox_uid,
                &expected.pod_uid,
            ),
            (name, uid, &request.pod_uid),
        ) || !assignment_label_matches(
            request
                .environment
                .get("CHRONO_RUNTIME_CONTROL_TOKEN")
                .map(String::as_str),
            Some(&self.control_token(name)),
        ) {
            return Err(rejected("runtime assignment authority mismatch"));
        }
        Ok(())
    }

    // formal: blocked — Supply the current typed Sandbox and Pod-binding port. | Adapter provider reads and native origin type | Keep the original handle and expected binding. | agent_sandbox::native::assignment::tests::exec_refuses_failed_missing_oversized_or_mismatched_receipts_and_identity_races
    async fn assignment_identity(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
        request: &RuntimeBootstrapRequest,
    ) -> Result<kube::api::DynamicObject> {
        let (name, _) = super::parse_handle(runtime)?;
        assignment::assignment_identity(
            &self.pods,
            name,
            expected,
            request,
            self.get(runtime),
            async |object: &kube::api::DynamicObject| self.verify_assignment_origin(object).await,
            |object, pod| self.pod_binding_from_opt(object, pod),
        )
        .await
    }

    // formal: blocked — Revalidate the same retained native Home origin and Claim before confirming the member UID. | Original native Home and Claim types and provider API | Preserve malformed origin, origin scope, Claim, member, then UID order. | agent_sandbox::native::pool::backend_tests::assignment_cache::bootstrap_proof_tests::native_bootstrap_rechecks_all_authority_after_exec_before_binding_or_caching
    async fn verify_assignment_origin(&self, object: &kube::api::DynamicObject) -> Result<()> {
        if let Some(encoded) = object.annotations().get(super::NATIVE_HOME_ANNOTATION) {
            let origin: super::NativePoolHomeOrigin = serde_json::from_str(encoded)
                .map_err(|_| rejected("invalid native runtime origin"))?;
            origin.validate_for(
                &self.config.namespace,
                &self.config.deployment,
                &origin.claim.request.home,
            )?;
            self.pools.observe_claim(&origin.claim).await?;
            self.pools.member_owned(object, &origin.claim)?;
            if !assignment_label_matches(object.uid().as_deref(), Some(&origin.sandbox_uid)) {
                return Err(rejected("native Sandbox changed during runtime assignment"));
            }
        }
        Ok(())
    }

    // formal: blocked — Forward the original Pod name and bootstrap request. | Adapter exec transport and Layer 3 error bridge | Preserve the existing caller result. | agent_sandbox::native::assignment::tests::exec_uses_only_stdin_and_accepts_exact_successful_receipt_after_identity_recheck
    pub(super) async fn deliver_assignment(
        &self,
        pod_name: &str,
        request: &RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapReceipt> {
        Ok(assignment::deliver_assignment(&self.pods, pod_name, request).await?)
    }
}

#[cfg(test)]
use assignment::{
    parse_typed_assignment_refusal, sanitize_assignment_output, TypedAssignmentRefusal,
    RECEIPT_LIMIT, REFUSAL_DETAIL_LIMIT, STDERR_LIMIT,
};

#[cfg(test)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[cfg(test)]
#[path = "assignment_tests.rs"]
mod tests;
