//! The worker contract on the in-memory store, whose state is still in Layer 2.

use super::*;
use layer2_core::sandbox::store::InMemorySandboxStore;

#[async_trait]
impl AgentCommandWorkerStore for InMemorySandboxStore {
    async fn command_work_page(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        finish_command_work_page(self.command_work_rows(page).await?, page)
    }

    async fn command_reconcile_heads(
        &self,
        agent_ids: &[AgentId],
    ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError> {
        InMemorySandboxStore::command_reconcile_heads(self, agent_ids).await
    }

    async fn reject_unclaimed_command(
        &self,
        id: &AgentCommandId,
        expected_revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        InMemorySandboxStore::reject_unclaimed_command(self, id, expected_revision, code, now).await
    }

    async fn reconcile_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        InMemorySandboxStore::reconcile_command(self, id).await
    }

    async fn claim_next_command(
        &self,
        request: CommandClaimRequest,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::claim_next_command(self, request).await
    }

    async fn claim_observed_command(
        &self,
        request: CommandClaimRequest,
        command_id: &AgentCommandId,
        expected_revision: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        InMemorySandboxStore::claim_observed_command(self, request, command_id, expected_revision)
            .await
    }

    async fn renew_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError> {
        InMemorySandboxStore::renew_command_claim(self, claim, now, expires_at).await
    }

    async fn release_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        InMemorySandboxStore::release_command_claim(self, claim, now).await
    }

    async fn reject_command(
        &self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        InMemorySandboxStore::reject_command(self, claim, code, now).await
    }
}
