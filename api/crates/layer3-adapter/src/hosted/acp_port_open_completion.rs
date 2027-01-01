//! Exact native setup evidence supplements a missing durable confirmation only.
use crate::ingress_budget::diagnostic::text;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::acp::Bridge;
use crate::AdapterError;
#[cfg(test)]
use cma_sandbox_adapter::acp_open_completion::uuid4;
pub(super) use cma_sandbox_adapter::acp_open_completion::CurrentOpen;
pub use cma_sandbox_adapter::acp_open_completion::HostedOpenCompletionProtocol;
use cma_sandbox_adapter::acp_open_completion::{self as native, CompletionReceipt, CurrentOpens};

pub(super) enum RetainedCompletion {
    Legacy(CompletionReceipt),
    Admitted(crate::ingress_budget::SharedOwned<CompletionReceipt>),
}

impl std::ops::Deref for RetainedCompletion {
    type Target = CompletionReceipt;
    fn deref(&self) -> &CompletionReceipt {
        match self {
            Self::Legacy(receipt) => receipt,
            Self::Admitted(receipt) => receipt,
        }
    }
}

impl Bridge {
    pub(super) async fn read_open_completion(
        &self,
        protocol: HostedOpenCompletionProtocol,
        conversation: &str,
        digest: &str,
    ) -> crate::Result<RetainedCompletion> {
        let HostedOpenCompletionProtocol::V1 = protocol;
        let _request_storage = super::acp::ingress::identity::json_storage(
            self.ingress.as_ref(),
            &(conversation, digest, uuid::Uuid::nil()),
        )?;
        let challenge = uuid::Uuid::new_v4().to_string();
        // This uses the same authenticated, boot-bound socket as initialize.
        // No source is re-resolved and no native close/load/prompt is issued.
        let result = self
            .call_within(
                "cma/open-completion",
                json!({"action":"read", "sessionId":conversation,
                    "bindingDigest":digest, "challenge":challenge}),
                Duration::from_secs(3),
            )
            .await
            .map_err(|_| unavailable())?;
        let receipt = match &self.ingress {
            Some(policy) => {
                let admission = super::acp::ingress::typed::TypedAdmission::new::<CompletionReceipt>(
                    &result, policy,
                )?;
                RetainedCompletion::Admitted(
                    admission
                        .decode::<CompletionReceipt>(&result)
                        .map_err(|_| unavailable())?
                        .into_shared()?,
                )
            }
            None => RetainedCompletion::Legacy(
                CompletionReceipt::deserialize(&*result).map_err(|_| unavailable())?,
            ),
        };
        if !receipt.authentic(conversation, &challenge, digest) {
            return Err(unavailable());
        }
        Ok(receipt)
    }

    pub(super) async fn recheck_open_completion(
        &self,
        protocol: HostedOpenCompletionProtocol,
        previous: RetainedCompletion,
    ) -> crate::Result<()> {
        let current = self
            .read_open_completion(protocol, previous.binding().0, previous.binding().1)
            .await?;
        // Every read has its own challenge; all native incarnation fields must
        // remain identical across handshake settings and before publication.
        if !previous.same_owner(&current) {
            return Err(unavailable());
        }
        Ok(())
    }
}

impl Bridge {
    /// Read-only: lists the process's completed opens. Adoption is verified
    /// again through the exact completion receipt before any use.
    pub(super) async fn current_open_completion(
        &self,
        protocol: HostedOpenCompletionProtocol,
        digest: &str,
    ) -> crate::Result<CurrentOpen> {
        let HostedOpenCompletionProtocol::V1 = protocol;
        let _request_storage = super::acp::ingress::identity::json_storage(
            self.ingress.as_ref(),
            &(digest, uuid::Uuid::nil()),
        )?;
        // A runtime without the action keeps today's refusal; never guess.
        let support = self
            .call_frame_within(
                "cma/open-completion",
                json!({"action": "support"}),
                Duration::from_secs(3),
            )
            .await?;
        if cma_sandbox_adapter::acp_evidence::retained_restore(
            support.pointer("/error/code").and_then(Value::as_i64),
        ) {
            return Ok(CurrentOpen::Legacy);
        }
        let support = super::acp::rpc_result("cma/open-completion", support)?;
        if support.get("supported") != Some(&Value::Bool(true))
            || support.get("version").and_then(Value::as_u64) != Some(1)
        {
            return Err(unavailable());
        }
        if support.get("current") != Some(&Value::Bool(true)) {
            return Ok(CurrentOpen::Legacy);
        }
        let challenge = uuid::Uuid::new_v4().to_string();
        let result = self
            .call_within(
                "cma/open-completion",
                json!({"action": "current", "challenge": challenge}),
                Duration::from_secs(3),
            )
            .await
            .map_err(|_| unavailable())?;
        let opens = match &self.ingress {
            Some(policy) => {
                let admission = super::acp::ingress::typed::TypedAdmission::new::<CurrentOpens>(
                    &result, policy,
                )?;
                let decoded = admission
                    .decode::<CurrentOpens>(&result)
                    .map_err(|_| unavailable())?;
                native::current_choice(&decoded, &challenge, digest).map_err(|_| unavailable())?
            }
            None => native::current_choice(
                &CurrentOpens::deserialize(&*result).map_err(|_| unavailable())?,
                &challenge,
                digest,
            )
            .map_err(|_| unavailable())?,
        };
        Ok(opens)
    }
}

pub(super) fn binding_digest(cwd: &str, servers: &[Value]) -> crate::Result<String> {
    native::binding_digest(cwd, servers).map_err(|_| unavailable())
}

pub(super) enum BindingDigest {
    Legacy(String),
    Admitted(crate::ingress_budget::SharedOwned<String>),
}

impl std::ops::Deref for BindingDigest {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Self::Legacy(value) => value.as_str(),
            Self::Admitted(value) => value.as_str(),
        }
    }
}

pub(super) fn binding_digest_with_policy(
    cwd: &str,
    servers: &[Value],
    policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
) -> crate::Result<BindingDigest> {
    use crate::ingress_budget::{sizing, AllocationPlan, IngressClass};
    let Some(policy) = policy else {
        return binding_digest(cwd, servers).map(BindingDigest::Legacy);
    };
    let plan = native::PreparedDigest::prepare(cwd, servers).map_err(|_| unavailable())?;
    let keys = plan.keys();
    let result = policy.reserve(
        IngressClass::Data,
        AllocationPlan::new(
            "open-completion digest",
            &[67, sizing::shared_owner_bytes::<String>()],
        )?,
    )?;
    // Each object allocates one exact-capacity pointer vector. Parent vectors
    // remain live during recursive values; summing the entire tree covers that
    // overlap. sort_unstable_by is in-place and does not allocate sort scratch.
    let _working = policy.reserve(
        IngressClass::Transformation,
        AllocationPlan::new(
            "canonical digest key ordering",
            &[sizing::array_bytes::<&String>(keys)?],
        )?,
    )?;
    result
        .try_initialize_static(|| {
            plan.finish()
                .map_err(|_| crate::ingress_budget::AdmissionRefusal::InvalidPlan {
                    phase: "open-completion digest",
                })
        })
        .map(BindingDigest::Admitted)
        .map_err(|_| unavailable())
}

#[cfg(test)]
fn canonical_json(value: &Value) -> crate::Result<String> {
    native::canonical_json(value).map_err(|_| unavailable())
}

fn unavailable() -> AdapterError {
    AdapterError::Unavailable(text("exact completed conversation setup is not available"))
}

#[cfg(test)]
#[path = "acp_open_completion_digest_tests.rs"]
mod digest_tests;
