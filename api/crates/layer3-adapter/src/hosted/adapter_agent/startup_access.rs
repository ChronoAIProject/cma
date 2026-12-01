use super::super::HostedAdapter;
use crate::hosted::access_tools::{
    numbered_access_tool_request, numbered_payload_digest, HostedAccessToolBinding,
    HostedAccessToolSource, NumberedAccessToolOpen,
};
use crate::hosted::tool_confirmation;
use crate::wire::{v4::MutationProvenance, FencedRequest};
use crate::{AdapterError, AgentOpenRequest, RuntimeHandle};

pub(super) struct StartupAccess<'a, T> {
    source: &'a dyn HostedAccessToolSource,
    attachment: AgentOpenRequest,
    payload_sha256: String,
    provenance: &'a MutationProvenance,
    authority_fence: u64,
    binding: HostedAccessToolBinding,
    pub(super) transport: FencedRequest<T>,
}

impl<T> StartupAccess<'_, T> {
    fn identity(&self) -> NumberedAccessToolOpen<'_> {
        NumberedAccessToolOpen {
            attachment: &self.attachment,
            payload_sha256: &self.payload_sha256,
            provenance: self.provenance,
            authority_fence: self.authority_fence,
        }
    }

    pub(super) async fn confirm(&self, conversation: &str) -> crate::Result<()> {
        let identity = self.identity();
        tool_confirmation::confirm(|| {
            self.source
                .confirm_numbered_open(&self.binding, &identity, conversation)
        })
        .await
    }
}

pub(super) async fn startup_access<'a, T: Clone + serde::Serialize>(
    adapter: &'a HostedAdapter,
    handle: &RuntimeHandle,
    request: &'a FencedRequest<T>,
    (effect, slot, conversation): (&str, &crate::AgentSlot, Option<&str>),
) -> crate::Result<Option<StartupAccess<'a, T>>> {
    let invalid = || AdapterError::Rejected("invalid numbered access tool authority".into());
    if request.startup_access_tool.is_some() {
        return Err(invalid());
    }
    let (Some(source), Some(attachment)) = (
        adapter.access_tools.as_deref(),
        numbered_access_tool_request(),
    ) else {
        return Ok(None);
    };
    if attachment.operation_id != effect
        || !crate::provider_finality::digest(effect)
        || &attachment.options.slot != slot
        || attachment.resume_conversation.as_deref() != conversation
        || !attachment.has_valid_sha256()
    {
        return Err(invalid());
    }
    adapter
        .validate_options(handle, &attachment.options)
        .await?;
    if attachment.options.own_credential {
        return Ok(None);
    }
    let payload_sha256 = numbered_payload_digest(&request.request)?;
    let provenance = request.provenance.as_ref().ok_or_else(invalid)?;
    let identity = NumberedAccessToolOpen {
        attachment: &attachment,
        payload_sha256: &payload_sha256,
        provenance,
        authority_fence: request.authority_fence,
    };
    let Some(binding) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        source.resolve_numbered(handle, &identity),
    )
    .await
    .map_err(|_| AdapterError::Unavailable("numbered access tool enrollment timed out".into()))??
    else {
        return Ok(None);
    };
    binding.require_request(handle, &attachment, request.authority_fence)?;
    if conversation.is_some_and(|conversation| !binding.retained_for(conversation)) {
        return Err(invalid());
    }
    let mut transport = request.clone();
    transport.startup_access_tool = Some(binding.startup_tool());
    Ok(Some(StartupAccess {
        source,
        attachment,
        payload_sha256,
        provenance,
        authority_fence: request.authority_fence,
        binding,
        transport,
    }))
}
