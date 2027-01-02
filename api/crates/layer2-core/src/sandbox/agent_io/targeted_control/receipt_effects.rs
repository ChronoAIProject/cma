//! Existing receipt-only ResourceAccess and command Store effects.
use crate::resource_access::{
    AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError, ResourceAccessService,
    ResourceAccessSnapshot, ResourceCapability, ResourceOwner, ResourceTarget,
};
use crate::ids::AgentCommandId;

use super::{AdmittedTargetedControl, TargetedControlStatusView};
use super::super::{
    AdmittedAgentCommand, AgentAuthorizationRevision, AgentCommandService, CommandAdmissionError,
};

pub struct TargetedControlReceiptEffects<'a> {
    commands: &'a AgentCommandService,
    access: ResourceAccessService,
}

impl AgentCommandService {
    // formal: no decision — Use the existing receipt-only resource snapshot configuration.
    pub fn targeted_control_receipt_effects(&self) -> TargetedControlReceiptEffects<'_> {
        TargetedControlReceiptEffects {
            commands: self,
            access: self.access.for_control_receipt(),
        }
    }
}

impl TargetedControlReceiptEffects<'_> {
    // formal: no decision — Read the same retained ViewHistory grant.
    pub async fn authorize(
        &self,
        context: &CallerContext,
        credential: &str,
        target: &ResourceTarget,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.access.authorize(
            context, Some(credential), target, ResourceCapability::ViewHistory, AccessPurpose::Read,
        ).await
    }

    // formal: no decision — Observe the existing receipt authority for this resource owner.
    pub async fn authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &ResourceOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAdmissionError> {
        Ok(self.commands.authority.control_receipt_authority(context, credential, owner).await?)
    }

    // formal: no decision — Preserve the original scoped retained receipt lookup.
    pub async fn receipt(
        &self,
        scope: &str,
        key: &str,
    ) -> Result<Option<AdmittedTargetedControl>, super::super::CommandLedgerError> {
        self.commands.store.read_control_receipt(scope, key).await
    }

    // formal: no decision — Read the original command selected by the retained binding.
    pub async fn command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, super::super::CommandLedgerError> {
        self.commands.store.get_command(id).await
    }

    // formal: no decision — Revalidate the same ViewHistory resource on the receipt snapshot path.
    pub async fn current(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        self.access.current_read_snapshot(authorized, target, ResourceCapability::ViewHistory).await
    }

    // formal: no decision — Project the accepted receipt through its original view.
    pub fn view(&self, record: &AdmittedTargetedControl) -> TargetedControlStatusView {
        TargetedControlStatusView::from_record(record)
    }
}
