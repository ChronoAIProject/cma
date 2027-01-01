use super::{HostedAttachmentIdentity, HostedMutation};
use crate::{AdapterError, RetirementPod};
use crate::hosted_provider_endpoint as endpoint;
use std::ops::Deref;

pub(super) use endpoint::NativeRuntimeIdentity;
type Inner = endpoint::RuntimeEndpoint<RetirementPod, AdapterError>;

#[derive(Clone, Debug)]
pub(super) struct RuntimeEndpoint(Inner);

impl Deref for RuntimeEndpoint {
    type Target = Inner;

    // formal: no decision — Borrow the original moved endpoint.
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl RuntimeEndpoint {
    // formal: blocked — Resolve the original provider proxy address. | URL parser | Preserve the checked scheme and authority refusals from the moved endpoint. | hosted::live::provider_endpoint::tests::endpoint_authority_and_suffix_injection_is_rejected
    pub(super) fn parse(provider_base: &str, advertised: &str) -> crate::Result<Self> {
        Inner::parse(provider_base, advertised).map(Self)
    }

    // formal: no decision — Forward the original control token to the moved endpoint.
    pub(super) fn with_control_token(self, token: String) -> Self {
        Self(self.0.with_control_token(token))
    }

    // formal: no decision — Forward the original Accept header to the moved endpoint.
    pub(super) fn with_accept(self, accept: &'static str) -> Self {
        Self(self.0.with_accept(accept))
    }

    // formal: no decision — Carry the exact acknowledged Sandbox header.
    pub(super) fn with_sandbox_owner(self, header: (&'static str, http::HeaderValue)) -> Self {
        Self(self.0.with_sandbox_owner(header))
    }

    // formal: no decision — Forward the challenge's startup receiver opt-in.
    pub(super) fn with_startup_receiver(self, startup_receiver: bool) -> Self {
        Self(self.0.with_startup_receiver(startup_receiver))
    }

    // formal: blocked — Qualify the actual native mutation kind. | Wire mutation enum projection | Delegate native request selection to the owner rule with the actual route. | hosted::live::provider_endpoint::tests::v4_wire::stop_agent
    pub(super) fn for_mutation(self, mutation: Option<&HostedMutation>) -> Self {
        Self(self.0.for_mutation(mutation.map(HostedMutation::route)))
    }

    // formal: no decision — Forward the original handle and bound Pod unchanged.
    pub(super) fn with_native_binding(
        self,
        handle: crate::RuntimeHandle,
        binding: crate::agent_sandbox::native::PodBinding,
    ) -> Self {
        Self(self.0.with_native_binding(handle, binding))
    }

    // formal: blocked — Keep the original direct receiver conversion. | Layer 3 RetirementPod conversion | Preserve the same optional receiver from the actual binding. | hosted::live::provider_endpoint::tests::native_receiver_prefers_converted_binding_and_preserves_direct_fallback
    pub(super) fn with_direct_receiver(
        self,
        handle: &crate::RuntimeHandle,
        binding: &crate::agent_sandbox::native::PodBinding,
    ) -> Self {
        Self(self.0.with_direct_receiver(handle, binding))
    }

    // formal: no decision — Forward the exact captured native identity.
    pub(super) fn with_native_identity(self, identity: NativeRuntimeIdentity) -> Self {
        Self(self.0.with_native_identity(identity))
    }

    // formal: blocked — Render the actual v4 mutation path through its original route. | Wire mutation enum and URL path encoding | Preserve the original purge slot, path and error mapping. | hosted::live::provider_endpoint::tests::v4_wire::purge_agent_slot
    pub(super) fn v4_mutation(&self, mutation: &HostedMutation) -> crate::Result<url::Url> {
        self.0.v4_mutation(mutation.route())
    }

    // formal: blocked — Render the exact accepted attachment receipt query. | URL query encoding | Forward all original identity values and the optional stream. | hosted::live::provider_endpoint::tests::conversation_for_receipt_encodes_the_exact_identity_and_stream
    pub(super) fn conversation_for_receipt(
        &self,
        identity: &HostedAttachmentIdentity,
    ) -> crate::Result<url::Url> {
        self.0.conversation_for_receipt(
            identity.slot.as_str(),
            &identity.boot_id,
            &identity.rt_op_id,
            identity.conversation_id.0.as_ref(),
            identity.stream_id,
        )
    }
}

#[cfg(test)]
#[path = "provider_endpoint_tests.rs"]
mod tests;
