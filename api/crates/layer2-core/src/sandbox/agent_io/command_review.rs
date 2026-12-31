use super::{
    admission_service::bounded, AgentCommandService, AgentResponseStatus, CommandAdmissionError,
    CommandLedgerError, CommandStatusView,
};
use crate::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::{
        AccessPurpose, CallerContext, ResourceCapability, ResourceOwner, ResourceTarget,
    },
    sandbox::{store::Page, AgentOperationDelivery},
    AgentId,
};
use cma_conversation_domain::response_control::{valid_review_page, waits_for_review};

pub use cma_conversation_domain::response_control::MAX_REVIEW_ROWS as MAX_COMMAND_REVIEW_PAGE;

pub struct CommandReview {
    pub command_id: AgentCommandId,
    pub response_id: AgentResponseId,
    pub status: AgentResponseStatus,
    pub delivery: AgentOperationDelivery,
}

impl AgentCommandService {
    pub async fn command_reviews(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent: &AgentId,
        after: u64,
        limit: usize,
    ) -> Result<Page<CommandReview>, CommandAdmissionError> {
        if !context.validate_principal() || context.actor.ordinary_subject().is_none() {
            return Err(CommandLedgerError::NotFound.into());
        }
        if !valid_review_page(limit, after) {
            return Err(CommandLedgerError::Invalid.into());
        }

        let target = ResourceTarget::Agent {
            agent_id: agent.clone(),
        };
        let capability = ResourceCapability::ViewHistory;
        let authorized = bounded(self.access.authorize(
            context,
            credential,
            &target,
            capability,
            AccessPurpose::Read,
        ))
        .await??;
        let owner = ResourceOwner::Person {
            subject: context.caller.subject.clone(),
        };
        if authorized
            .snapshot
            .scope(&target)
            .map_err(crate::resource_access::ResourceAccessError::from)?
            .owner
            != owner
        {
            return Err(CommandLedgerError::NotFound.into());
        }

        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store
                    .command_review_page(agent, &context.caller.subject, after, limit),
            )
            .await;
        self.fence(&authorized, &target, capability).await?;
        let page = result??;
        let items = page
            .items
            .iter()
            .map(|record| {
                record.validate()?;
                let envelope = &record.receipt.envelope;
                if !waits_for_review(
                    &envelope.agent_id == agent && envelope.owner == owner,
                    record.status.is_terminal(),
                    record.work.dispatch.is_some(),
                ) {
                    return Err(CommandLedgerError::Corrupt);
                }
                let status = CommandStatusView::from_record(record);
                Ok(CommandReview {
                    command_id: status.receipt.command_id,
                    response_id: status
                        .receipt
                        .response_id
                        .ok_or(CommandLedgerError::Corrupt)?,
                    status: status.status,
                    delivery: status.delivery.ok_or(CommandLedgerError::Corrupt)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Page {
            items,
            next: page.next,
        })
    }
}
