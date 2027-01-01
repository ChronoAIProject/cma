//! Layer 3 typed authority and error ports for native Runtime assignment.
use cma_sandbox_adapter::{
    assignment::{self, AssignmentError},
    assignment_policy::{assignment_authority, assignment_label_matches},
};
use kube::ResourceExt;

use super::{api_error, rejected, unavailable, AgentSandboxClient, PodBinding};
use crate::{
    runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest},
    AdapterError, Result, RuntimeHandle,
};

pub(super) use assignment::ASSIGN_TIMEOUT;

impl From<AssignmentError> for AdapterError {
    // formal: blocked — Preserve source errors across the Adapter port. | Kubernetes observation and Runtime Wire error types | Keep the original provider telemetry and typed refusal.
    fn from(error: AssignmentError) -> Self {
        match error {
            AssignmentError::Provider(error) => api_error(error),
            AssignmentError::Rejected(detail) => Self::Rejected(detail),
            AssignmentError::Unavailable(detail) => unavailable(detail),
            AssignmentError::Wire(error) => error.into(),
        }
    }
}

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

    // formal: blocked — Validate the original receipt before sending staging startup confirmation. | Runtime Wire receipt validation and Adapter delivery | Preserve the receipt, request, binding and send order.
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

    // formal: blocked — Present the request validation and exact retained identities to the proof. | Runtime Wire request, handle parser and existing token derivation | Preserve all four authority matches before I/O.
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

    // formal: blocked — Supply the current typed Sandbox and Pod-binding port. | Adapter provider reads and native origin type | Keep the original handle and expected binding.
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

    // formal: blocked — Revalidate the same retained native Home origin and Claim before confirming the member UID. | Original native Home and Claim types and provider API | Preserve malformed origin, origin scope, Claim, member, then UID order.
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

    // formal: blocked — Forward the original Pod name and bootstrap request. | Adapter exec transport and Layer 3 error bridge | Preserve the existing caller result.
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
