//! Bind the original public transport and ownership types.
cma_sandbox_adapter::hosted_access_tools_binding!();

#[cfg(test)]
#[path = "access_tools/numbered_tests.rs"]
mod numbered_tests;

impl HostedAccessToolBinding {
    // formal: blocked — Admit the original nine-field snapshot before initializing the shared binding. | Ingress allocation planning and admission | Preserve all actual field sizes, the data class and the original admission error. | hosted::acp_access_tool_tests::access_tool_is_negotiated_for_new_and_resumed_conversations
    pub(super) fn clone_admitted(
        &self,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<crate::ingress_budget::SharedOwned<Self>, crate::ingress_budget::AdmissionRefusal>
    {
        use crate::ingress_budget::{sizing, AllocationPlan, IngressClass};
        // Derived Clone copies each String at its length. All other fields are
        // inline; the shared payload and custody headers have separate space.
        let plan = AllocationPlan::checked(
            "installed access binding snapshot",
            &[
                self.endpoint.len(),
                self.credential.expose().len(),
                self.runtime.0.len(),
                self.agent.0.len(),
                self.request_sha256.len(),
                self.retained_conversation.as_ref().map_or(0, String::len),
                self.prepared_conversation.as_ref().map_or(0, String::len),
                self.reopened_conversation.as_ref().map_or(0, String::len),
                sizing::shared_owner_bytes::<Self>(),
            ],
        )?;
        Ok(policy
            .admit(IngressClass::Data, plan)?
            .initialize(|| self.clone()))
    }
}
