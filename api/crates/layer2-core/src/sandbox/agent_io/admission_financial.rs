use crate::sandbox::{
    financial_admission::{FinancialAdmission, FinancialPayer, SpendingAction},
    AgentApprovalDecision, AgentOperationError, Sandbox,
};

use super::{AgentCommand, AgentCommandService};

impl AgentCommandService {
    pub(in crate::sandbox::agent_io) fn financial_for_command(
        &self,
        command: &AgentCommand,
    ) -> Option<&dyn FinancialAdmission> {
        self.financial_admission.as_deref().filter(|_| {
            matches!(
                command,
                AgentCommand::Message { .. }
                    | AgentCommand::Steer { .. }
                    | AgentCommand::AnswerApproval {
                        decision: AgentApprovalDecision::Allow,
                        ..
                    }
            )
        })
    }

    pub(in crate::sandbox::agent_io) async fn require_financial_current(
        &self,
        sandbox: &Sandbox,
        command: &AgentCommand,
    ) -> Result<(), AgentOperationError> {
        if let Some(financial) = self.financial_for_command(command) {
            financial
                .require_current(
                    FinancialPayer::for_sandbox(sandbox),
                    SpendingAction::ContinueCompute,
                )
                .await
                .map_err(AgentOperationError::Financial)?;
        }
        Ok(())
    }
}
