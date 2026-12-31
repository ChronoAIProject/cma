//! Hand the ownership store's bounded observations to operator diagnostics.
use super::super::work_schema::require;
use super::*;
use crate::binding_diagnostics::{MemberPage, MembershipSource};
use layer2_core::{
    binding_diagnostics::{BindingDiagnosticsError, MAX_HOLDS_PER_REPORTER, MAX_REPORTERS},
    SubjectId,
};
use std::collections::BTreeMap;
use store::member_view::{observed_owners, Unobserved};

/// The holds that every reporter together may name.
const MAX_HOLDS: usize = MAX_REPORTERS * MAX_HOLDS_PER_REPORTER;

#[async_trait::async_trait]
impl MembershipSource for MongoSandboxStore {
    async fn list(&self) -> Result<MemberPage, BindingDiagnosticsError> {
        let Some(ownership) = self.agent_ownership.as_deref() else {
            return Err(BindingDiagnosticsError::Unavailable);
        };
        let page = ownership
            .observed_members(MAX_REPORTERS)
            .await
            .map_err(unavailable_view)?;
        Ok(MemberPage {
            members: page.members,
            truncated: page.truncated,
        })
    }

    async fn check(&self, sender: &str, recipient: &str) -> Result<(), BindingDiagnosticsError> {
        let Some(ownership) = self.agent_ownership.as_deref() else {
            return Err(BindingDiagnosticsError::Unavailable);
        };
        ownership
            .require_live_members(sender, recipient)
            .await
            .map_err(unavailable_view)
    }

    async fn current_owners(
        &self,
        ids: &[SandboxId],
    ) -> Result<BTreeMap<SandboxId, SubjectId>, BindingDiagnosticsError> {
        observed_owners(&self.sandboxes, ids, MAX_HOLDS, require)
            .await
            .map_err(unavailable_view)
    }
}

fn unavailable_view(_: Unobserved) -> BindingDiagnosticsError {
    BindingDiagnosticsError::Unavailable
}

#[cfg(test)]
#[path = "binding_diagnostics_tests.rs"]
mod tests;
