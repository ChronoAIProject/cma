//! Existing supervisor file operations bound to one Agent's retained home.
use super::acp::shared::Shared;
use crate::ingress_budget::source_erasure::HostedOwned;

type HostedShared<T> = cma_sandbox_adapter::hosted_acp_shared::Shared<T, HostedOwned<T>>;
use crate::ingress_budget::diagnostic::text;
use binding::Initial;
use cma_sandbox_adapter::managed_context_goal::goal_receipt_matches;
use std::sync::Arc;
#[cfg(test)]
use transport_admission::TransportAttachment;

#[path = "managed_context/binding_caller.rs"]
pub(in crate::hosted) mod binding;

#[path = "managed_context/guidance_admission_caller.rs"]
pub(in crate::hosted) mod guidance_admission;
#[path = "managed_context/instructions_admission_caller.rs"]
pub(in crate::hosted) mod instructions_admission;
#[path = "managed_context/receipt_admission_caller.rs"]
pub(in crate::hosted) mod receipt_admission;
#[path = "managed_context/transport_caller.rs"]
pub(in crate::hosted) mod transport;
#[path = "managed_context/transport_admission_caller.rs"]
pub(in crate::hosted) mod transport_admission;
#[path = "managed_context/transport_goal_caller.rs"]
mod transport_goal;
#[path = "managed_context/transport_goal_admission_caller.rs"]
mod transport_goal_admission;

#[cfg(test)]
#[path = "managed_context/receipt_tests.rs"]
mod receipt_tests;

#[cfg(test)]
#[path = "managed_context/binding_storage_tests.rs"]
mod binding_storage_tests;

#[cfg(test)]
#[path = "managed_context/binding_membership_tests.rs"]
mod binding_membership_tests;

#[cfg(test)]
#[path = "managed_context/binding_fixture.rs"]
pub(in crate::hosted) mod binding_fixture;

#[cfg(test)]
use base64::Engine as _;
#[cfg(test)]
use sha2::{Digest as _, Sha256};

use super::HostedBackend;
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, RuntimeHandle, RuntimeStatus, RuntimeStatusRequest};

#[derive(Clone)]
pub struct HostedContextRefresh(Shared<Binding>);
type Binding = cma_sandbox_adapter::ManagedContextBinding<
    HostedShared<dyn HostedBackend>,
    RuntimeHandle,
    RuntimeStatusRequest,
    transport::ToolTransport,
    (
        HostedShared<dyn super::HostedAccessToolSource>,
        Initial<super::HostedAccessToolBinding>,
    ),
    (
        HostedShared<dyn super::HostedProviderToolSource>,
        Initial<super::HostedProviderToolBinding>,
    ),
>;

impl std::fmt::Debug for HostedContextRefresh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostedContextRefresh")
            .field("path", &self.0.path)
            .finish_non_exhaustive()
    }
}
impl PartialEq for HostedContextRefresh {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for HostedContextRefresh {}

impl HostedContextRefresh {
    // formal: blocked — Forward the original context and observed runtime identity into the moved receipt encoder. | Cross-crate Adapter receipt encoder | Pass the original handle, runtime status, path, session, and sequence to the checked receipt field projection. | hosted::managed_context::receipt_tests::receipt_hash_matches_the_existing_json_contract_for_every_field
    fn receipt(&self, status: &RuntimeStatus, session: &str, sequence: u64) -> String {
        use cma_sandbox_adapter::managed_context_receipt::{receipt, ManagedContextReceiptFields};

        receipt(ManagedContextReceiptFields {
            handle: &self.0.handle.0,
            sandbox: &status.sandbox_id,
            generation: status.generation,
            home: &status.home_identity,
            boot: &status.boot_id,
            path: &self.0.path,
            session,
            sequence,
        })
    }

    pub(super) fn new(
        backend: Arc<dyn HostedBackend>,
        handle: RuntimeHandle,
        identity: RuntimeStatusRequest,
        home: &str,
        cwd: String,
        tools: Vec<serde_json::Value>,
    ) -> crate::Result<Self> {
        let path =
            cma_sandbox_adapter::managed_context_binding::relative_home(home).ok_or_else(|| {
                AdapterError::Unsupported(text(
                    "Agent instructions require a retained complete home",
                ))
            })?;
        identity.validate()?;
        Ok(Self(Shared::Legacy(Arc::new(Binding {
            backend: HostedShared::Legacy(backend),
            handle,
            identity,
            path: format!("{path}/AGENTS.md"),
            cwd,
            tools,
            installed_transport: std::sync::RwLock::new(None),
            access: None,
            provider: None,
        }))))
    }

    pub(super) fn with_access(
        mut self,
        source: Arc<dyn super::HostedAccessToolSource>,
        binding: super::HostedAccessToolBinding,
    ) -> Self {
        self.legacy_mut().access = Some((HostedShared::Legacy(source), Initial::Legacy(binding)));
        self
    }
    pub(super) fn cwd(&self) -> &str {
        &self.0.cwd
    }

    pub(super) fn with_provider(
        mut self,
        source: Arc<dyn super::HostedProviderToolSource>,
        binding: super::HostedProviderToolBinding,
    ) -> Self {
        self.legacy_mut().provider = Some((HostedShared::Legacy(source), Initial::Legacy(binding)));
        self
    }

    fn legacy_mut(&mut self) -> &mut Binding {
        let Shared::Legacy(binding) = &mut self.0 else {
            panic!("admitted context bindings are immutable")
        };
        Arc::get_mut(binding).expect("new context binding is uniquely owned")
    }
    pub(super) fn tools(&self) -> Vec<serde_json::Value> {
        self.tools_for_transport(None)
            .expect("confirmed transport has one managed server")
    }

    async fn exchange(&self, request: RequestFrame) -> crate::Result<ResponseFrame> {
        let operation = request.operation();
        let response = self.0.backend.exchange(&self.0.handle, request).await?;
        match response {
            ResponseFrame::Failure(failure) if failure.operation == operation => {
                Err(super::reply::failure_error(failure))
            }
            response if super::reply::response_operation(&response) == operation => Ok(response),
            _ => Err(AdapterError::unexpected_reply("managed context")),
        }
    }
    async fn status(&self) -> crate::Result<RuntimeStatus> {
        let ResponseFrame::RuntimeStatus(status) = self
            .exchange(RequestFrame::RuntimeStatus(self.0.identity.clone()))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("managed context runtime"));
        };
        status.validate_for(&self.0.identity)?;
        if !cma_sandbox_adapter::hosted_managed_context_policy::managed_status_ready(
            true,
            status.agent_filesystem,
            status.credential_ready,
            status.restore_pending,
        ) {
            return Err(AdapterError::Unsupported(text(
                "runtime is not ready for managed context refresh",
            )));
        }
        Ok(status)
    }
    pub(super) async fn readiness_receipt(
        &self,
        session: &str,
        sequence: u64,
    ) -> crate::Result<String> {
        let status = self.status().await?;
        Ok(self.receipt(&status, session, sequence))
    }

    /// Confirm the failed instruction operation persisted exactly its desired
    /// bytes in this runtime generation before reloading the retained thread.
    pub(super) async fn confirm_instructions(&self, expected: &str) -> crate::Result<()> {
        let status = self.status().await?;
        let ResponseFrame::ReadAgentFile(file) = self
            .exchange(RequestFrame::ReadAgentFile(
                cma_sandbox_adapter::managed_context_instructions::instruction_read(
                    std::borrow::Cow::Owned(status),
                    self.0.path.clone(),
                ),
            ))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("retained instructions read"));
        };
        if !cma_sandbox_adapter::managed_context_relocation_policy::instruction_path(
            &file.path,
            &self.0.path,
        ) || !cma_sandbox_adapter::managed_context_instructions::instruction_bytes_match(
            &file, expected,
        )? {
            return Err(AdapterError::OperationIdentityConflict(text(
                "retained instructions do not match the pending settings operation",
            )));
        }
        Ok(())
    }
    /// Add only the managed block. The supervisor's existing descriptor-confined
    /// compare-and-swap preserves edits and rejects replacement boots or paths.
    pub(super) async fn append_guidance(
        &self,
        session: &str,
        sequence: u64,
        readiness_receipt: &str,
        guidance: &str,
        previous: &[String],
    ) -> crate::Result<()> {
        if !cma_sandbox_adapter::hosted_managed_context_policy::managed_guidance_allowed(
            guidance.as_bytes(),
        ) {
            return Err(AdapterError::Unsupported(text(
                "managed guidance is invalid",
            )));
        }
        let status = self.status().await?;
        if !cma_sandbox_adapter::hosted_managed_context_policy::managed_receipt_gate(
            sequence,
            (sequence != 0).then(|| self.receipt(&status, session, sequence) == readiness_receipt),
        ) {
            return Err(AdapterError::OperationIdentityConflict(text(
                "managed context readiness belongs to another runtime identity",
            )));
        }
        // This is control-plane maintenance, not shared filesystem access. The
        // binding fixes the owning runtime and exact Agent-home path before any
        // input is accepted; owner_access permits only that internal file here.
        let ResponseFrame::ReadAgentFile(file) = self
            .exchange(RequestFrame::ReadAgentFile(
                cma_sandbox_adapter::managed_context_instructions::instruction_read(
                    std::borrow::Cow::Borrowed(&status),
                    self.0.path.clone(),
                ),
            ))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("managed instructions read"));
        };
        if !cma_sandbox_adapter::managed_context_relocation_policy::instruction_path(
            &file.path,
            &self.0.path,
        ) {
            return Err(AdapterError::unexpected_reply("managed instructions path"));
        }
        let original = String::from_utf8(file.content()?)
            .map_err(|_| AdapterError::Rejected(text("Agent instructions are not UTF-8")))?;
        let Some(prepared) = cma_sandbox_adapter::managed_context_guidance::prepare_guidance(
            &original,
            guidance,
            previous,
            std::borrow::Cow::Owned(status),
            &self.0.path,
            || file.sha256,
        )
        .map_err(guidance_refusal)?
        else {
            return Ok(());
        };
        let ResponseFrame::WriteAgentFile(receipt) = self
            .exchange(RequestFrame::WriteAgentFile(prepared.request))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("managed instructions write"));
        };
        if !cma_sandbox_adapter::managed_context_guidance::guidance_written(
            &receipt,
            &self.0.path,
            &prepared.sha256,
            prepared.bytes,
        ) {
            return Err(AdapterError::Rejected(text(
                "runtime did not confirm managed instructions",
            )));
        }
        Ok(())
    }
}

// formal: no decision — Preserve the original diagnostic for each typed guidance refusal.
fn guidance_refusal(reason: cma_sandbox_adapter::GuidanceRefusal) -> AdapterError {
    use cma_sandbox_adapter::GuidanceRefusal;
    AdapterError::Unsupported(text(match reason {
        GuidanceRefusal::History => "managed guidance history is invalid",
        GuidanceRefusal::Capacity => "Agent instructions have no capacity for managed guidance",
    }))
}

#[cfg(test)]
fn replace_managed_prefix(
    original: &str,
    guidance: &str,
    previous: &[String],
) -> crate::Result<Option<String>> {
    cma_sandbox_adapter::replace_managed_prefix(original, guidance, previous)
        .map_err(guidance_refusal)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_replacement_preserves_exact_owner_bytes_and_replay_does_not_duplicate() {
        let owner = "Owner instructions.  \n";
        let old = "Managed v1";
        let old_long = "Managed v1\n\nManaged v2";
        let new = "Managed v1\n\nManaged v2\n\nManaged document tools.";
        let previous = vec![old.into(), old_long.into(), new.into()];
        for original in [
            owner.to_owned(),
            format!("{old}\n\n{owner}"),
            format!("{old_long}\n\n{owner}"),
        ] {
            assert_eq!(
                replace_managed_prefix(&original, new, &previous).unwrap(),
                Some(format!("{new}\n\n{owner}"))
            );
        }
        assert_eq!(
            replace_managed_prefix(&format!("{new}\n\n{owner}"), new, &previous).unwrap(),
            None
        );
        assert_eq!(replace_managed_prefix(new, new, &previous).unwrap(), None);
        assert_eq!(
            replace_managed_prefix("Managed v1 quoted in user text", new, &previous).unwrap(),
            Some(format!("{new}\n\nManaged v1 quoted in user text"))
        );
        assert!(replace_managed_prefix(&"x".repeat(32 * 1024), new, &previous).is_err());
    }
}

#[cfg(test)]
#[path = "managed_context_tests.rs"]
pub(super) mod writer_tests;
