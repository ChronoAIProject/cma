//! Existing supervisor file operations bound to one Agent's retained home.
use super::acp::shared::Shared;
use crate::hosted::live::source_ownership::HostedOwned;

type HostedShared<T> = crate::hosted_acp_shared::Shared<T, HostedOwned<T>>;
use crate::ingress_budget::diagnostic::text;
use binding::Initial;
use crate::managed_context_goal::goal_receipt_matches;
use std::sync::Arc;
#[cfg(test)]
use transport_admission::TransportAttachment;

#[path = "managed_context/binding_caller.rs"]
pub(in crate::hosted::live) mod binding;

#[path = "managed_context/guidance_admission_caller.rs"]
pub(in crate::hosted::live) mod guidance_admission;
#[path = "managed_context/instructions_admission_caller.rs"]
pub(in crate::hosted::live) mod instructions_admission;
#[path = "managed_context/receipt_admission_caller.rs"]
pub(in crate::hosted::live) mod receipt_admission;
#[path = "managed_context/transport_caller.rs"]
pub(in crate::hosted::live) mod transport;
#[path = "managed_context/transport_admission_caller.rs"]
pub(in crate::hosted::live) mod transport_admission;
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
pub(in crate::hosted::live) mod binding_fixture;

#[cfg(test)]
use base64::Engine as _;
#[cfg(test)]
use sha2::{Digest as _, Sha256};

use super::HostedBackend;
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, RuntimeHandle, RuntimeStatus, RuntimeStatusRequest};

#[derive(Clone)]
pub struct HostedContextRefresh(Shared<Binding>);
type Binding = crate::ManagedContextBinding<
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
    // formal: no decision — Format the existing context path without exposing the backend or credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostedContextRefresh")
            .field("path", &self.0.path)
            .finish_non_exhaustive()
    }
}
impl PartialEq for HostedContextRefresh {
    // formal: blocked — Compare the original context allocations by identity. | Arc and shared custody identity | Compare the actual shared owners, including legacy clones and separate allocations. | hosted::live::managed_context::writer_tests::legacy_context_mutation_requires_unique_legacy_custody
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for HostedContextRefresh {}

impl HostedContextRefresh {
    // formal: blocked — Forward the original context and observed runtime identity into the moved receipt encoder. | Cross-crate Adapter receipt encoder | Pass the original handle, runtime status, path, session, and sequence to the checked receipt field projection. | hosted::live::managed_context::receipt_tests::receipt_hash_matches_the_existing_json_contract_for_every_field
    fn receipt(&self, status: &RuntimeStatus, session: &str, sequence: u64) -> String {
        use crate::managed_context_receipt::{receipt, ManagedContextReceiptFields};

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

    // formal: blocked — Bind one legacy context to the original Home path and requested runtime identity. | Runtime status validation and shared allocation | Validate the complete Home and typed identity before publishing the binding. | hosted::live::managed_context::writer_tests::exact_home_write_uses_compare_and_swap_and_confirms_receipt
    pub(super) fn new(
        backend: Arc<dyn HostedBackend>,
        handle: RuntimeHandle,
        identity: RuntimeStatusRequest,
        home: &str,
        cwd: String,
        tools: Vec<serde_json::Value>,
    ) -> crate::Result<Self> {
        let path =
            crate::managed_context_binding::relative_home(home).ok_or_else(|| {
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

    // formal: blocked — Install the supplied Access binding and original source on the unique legacy owner. | Arc and legacy tool custody | Keep both original values in the existing context allocation. | hosted::live::acp::tests::transport_refresh_tests::transport_reattachment_confirmation_follows_exact_reload_and_settings_acknowledgements
    pub(super) fn with_access(
        mut self,
        source: Arc<dyn super::HostedAccessToolSource>,
        binding: super::HostedAccessToolBinding,
    ) -> Self {
        self.legacy_mut().access = Some((HostedShared::Legacy(source), Initial::Legacy(binding)));
        self
    }
    // formal: no decision — Borrow the original retained working directory.
    pub(super) fn cwd(&self) -> &str {
        &self.0.cwd
    }

    // formal: blocked — Install the supplied Provider binding and original source on the unique legacy owner. | Arc and legacy tool custody | Keep both original values in the existing context allocation. | hosted::live::acp::tests::provider_refresh_tests::provider_relay_confirmation_follows_same_session_reload_and_settings_acknowledgements
    pub(super) fn with_provider(
        mut self,
        source: Arc<dyn super::HostedProviderToolSource>,
        binding: super::HostedProviderToolBinding,
    ) -> Self {
        self.legacy_mut().provider = Some((HostedShared::Legacy(source), Initial::Legacy(binding)));
        self
    }

    // formal: blocked — Mutate only the original unique legacy context. | Arc unique-owner access | Refuse admitted or co-owned bindings before mutation. | hosted::live::managed_context::writer_tests::legacy_context_mutation_requires_unique_legacy_custody
    fn legacy_mut(&mut self) -> &mut Binding {
        let Shared::Legacy(binding) = &mut self.0 else {
            panic!("admitted context bindings are immutable")
        };
        Arc::get_mut(binding).expect("new context binding is uniquely owned")
    }
    // formal: blocked — Return the selected original legacy tool descriptors. | RwLock and JSON descriptor preparation | Keep the original confirmed tool transport and unique matching rule. | hosted::live::managed_context::transport::ingress_tests::isolated_managed_tool_copy_contract
    pub(super) fn tools(&self) -> Vec<serde_json::Value> {
        self.tools_for_transport(None)
            .expect("confirmed transport has one managed server")
    }

    // formal: blocked — Correlate the original reply with its requested operation. | Async provider exchange and Wire response | Apply the checked matching failure/success route before returning the original reply or diagnostic. | hosted::live::managed_context::writer_tests::lost_write_ack_replays_without_duplicate_and_corrupt_receipt_is_refused
    async fn exchange(&self, request: RequestFrame) -> crate::Result<ResponseFrame> {
        let operation = request.operation();
        let response = self.0.backend.exchange(&self.0.handle, request).await?;
        use crate::hosted_managed_context_policy::{instruction_reply_route, InstructionReplyObservation, InstructionReplyRoute};
        let observation = match &response {
            ResponseFrame::Failure(failure) => InstructionReplyObservation::Failure(failure.operation),
            frame => InstructionReplyObservation::Frame(crate::hosted_exchange::received_operation(frame)),
        };
        match instruction_reply_route(operation, observation) {
            InstructionReplyRoute::Failure => {
                let ResponseFrame::Failure(failure) = response else {
                    unreachable!("qualified instruction failure")
                };
                Err(super::reply::failure_error(failure))
            }
            InstructionReplyRoute::Continue => Ok(response),
            InstructionReplyRoute::Unexpected => Err(AdapterError::unexpected_reply("managed context")),
        }
    }
    // formal: blocked — Check the actual retained runtime identity and readiness before exposing status. | Provider runtime status and typed request | Preserve the original validation order and exact ready refusal. | hosted::live::managed_context::writer_tests::stale_runtime_readiness_receipt_never_writes_a_replacement_boot
    async fn status(&self) -> crate::Result<RuntimeStatus> {
        let ResponseFrame::RuntimeStatus(status) = self
            .exchange(RequestFrame::RuntimeStatus(self.0.identity.clone()))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("managed context runtime"));
        };
        status.validate_for(&self.0.identity)?;
        if !crate::hosted_managed_context_policy::managed_status_ready(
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
    // formal: blocked — Compute the original receipt only after the runtime status boundary. | Provider runtime read and receipt hashing | Bind the actual status, original session and sequence to the existing context. | hosted::live::managed_context::writer_tests::readiness_receipt_checks_original_bytes_and_zero_sequence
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
    // formal: blocked — Compare the actual retained instruction path and bytes before confirming. | Provider file read and typed decode | Use the original status identity, exact path and original expected contents. | hosted::live::managed_context::writer_tests::legacy_instruction_confirmation_checks_actual_file_bytes
    pub(super) async fn confirm_instructions(&self, expected: &str) -> crate::Result<()> {
        let status = self.status().await?;
        let ResponseFrame::ReadAgentFile(file) = self
            .exchange(RequestFrame::ReadAgentFile(
                crate::managed_context_instructions::instruction_read(
                    std::borrow::Cow::Owned(status),
                    self.0.path.clone(),
                ),
            ))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("retained instructions read"));
        };
        if !crate::managed_context_relocation_policy::instruction_path(
            &file.path,
            &self.0.path,
        ) || !crate::managed_context_instructions::instruction_bytes_match(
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
    // formal: blocked — Apply guidance only under the original runtime receipt and compare-and-swap. | Provider status, file read and write | Check guidance and actual receipt before reading instructions, preserve the owner bytes and require the exact write receipt. | hosted::live::managed_context::writer_tests::readiness_receipt_checks_original_bytes_and_zero_sequence
    pub(super) async fn append_guidance(
        &self,
        session: &str,
        sequence: u64,
        readiness_receipt: &str,
        guidance: &str,
        previous: &[String],
    ) -> crate::Result<()> {
        if !crate::hosted_managed_context_policy::managed_guidance_allowed(
            guidance.as_bytes(),
        ) {
            return Err(AdapterError::Unsupported(text(
                "managed guidance is invalid",
            )));
        }
        let status = self.status().await?;
        let matches = {
            let observed = (sequence != 0).then(|| self.receipt(&status, session, sequence));
            crate::hosted_managed_context_policy::managed_receipt_identity(
                sequence, observed.as_deref(), readiness_receipt,
            )
        };
        if !matches {
            return Err(AdapterError::OperationIdentityConflict(text(
                "managed context readiness belongs to another runtime identity",
            )));
        }
        // This is control-plane maintenance, not shared filesystem access. The
        // binding fixes the owning runtime and exact Agent-home path before any
        // input is accepted; owner_access permits only that internal file here.
        let ResponseFrame::ReadAgentFile(file) = self
            .exchange(RequestFrame::ReadAgentFile(
                crate::managed_context_instructions::instruction_read(
                    std::borrow::Cow::Borrowed(&status),
                    self.0.path.clone(),
                ),
            ))
            .await?
        else {
            return Err(AdapterError::unexpected_reply("managed instructions read"));
        };
        if !crate::managed_context_relocation_policy::instruction_path(
            &file.path,
            &self.0.path,
        ) {
            return Err(AdapterError::unexpected_reply("managed instructions path"));
        }
        let original = String::from_utf8(file.content()?)
            .map_err(|_| AdapterError::Rejected(text("Agent instructions are not UTF-8")))?;
        let Some(prepared) = crate::managed_context_guidance::prepare_guidance(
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
        if !crate::managed_context_guidance::guidance_written(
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
fn guidance_refusal(reason: crate::GuidanceRefusal) -> AdapterError {
    use crate::GuidanceRefusal;
    AdapterError::Unsupported(text(match reason {
        GuidanceRefusal::History => "managed guidance history is invalid",
        GuidanceRefusal::Capacity => "Agent instructions have no capacity for managed guidance",
    }))
}

#[cfg(test)]
// formal: no decision — Forward the three original inputs to the checked prefix replacement and refusal mapping.
fn replace_managed_prefix(
    original: &str,
    guidance: &str,
    previous: &[String],
) -> crate::Result<Option<String>> {
    crate::replace_managed_prefix(original, guidance, previous)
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
