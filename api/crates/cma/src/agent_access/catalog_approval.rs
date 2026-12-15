use super::*;

impl AgentAccessService {
    pub(super) async fn check_approval_catalog(
        &self,
        selection: &ApprovalSelection<'_>,
    ) -> Result<ApprovalCatalog, AgentAccessError> {
        let load = || self.store.agent_access_approval_catalog(selection);
        let current = load().await?;
        let ApprovalCatalog::Bound(mut approval) = current else {
            return Ok(current);
        };
        let result = self.verify_approval_catalog(selection, &approval).await;
        match result {
            Ok(bindings) => {
                approval.bindings = bindings;
                Ok(ApprovalCatalog::Bound(approval))
            }
            Err(error) => match load().await? {
                replay @ ApprovalCatalog::Replay(_) => Ok(replay),
                _ => Err(error),
            },
        }
    }

    async fn verify_approval_catalog(
        &self,
        selection: &ApprovalSelection<'_>,
        approval: &CatalogAdmission,
    ) -> Result<Vec<layer2_core::sandbox::agent_access_catalog::CatalogBinding>, AgentAccessError>
    {
        if approval.bindings.is_empty()
            && selection
                .scope
                .iter()
                .all(|service| approval.effective.contains(service))
        {
            return Ok(Vec::new());
        }
        let source = self
            .requestable_catalog
            .as_ref()
            .ok_or(AgentAccessError::CatalogUnavailable)?;
        let catalog = source
            .requestable_catalog(selection.owner, None)
            .await
            .map_err(|_| AgentAccessError::CatalogUnavailable)?;
        catalog.verify_bindings(&approval.bindings)?;
        catalog.bind_missing(selection.scope, &approval.effective)
    }
}
