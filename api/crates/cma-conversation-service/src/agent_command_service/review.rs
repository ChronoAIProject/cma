use super::{
    reading_rules::{personal_owner, review_item, review_page},
    record::{holder, known, owner as owner_view},
    *,
};
use crate::agent_command_worker::work_state;
use layer2_core::sandbox::{store::Page, AgentOperationDelivery};

pub struct CommandReview {
    pub command_id: AgentCommandId,
    pub response_id: AgentResponseId,
    pub status: AgentResponseStatus,
    pub delivery: AgentOperationDelivery,
}

impl AgentCommandService {
    // formal: core — List the commands that the person must review. | ResourceAccessService and AgentCommandStore | The page is fenced before it is read. A record that does not belong to the page is damage. Also decided by agent_command_service::caller_rules::known_caller, agent_command_service::reading_rules::review_page, agent_command_service::reading_rules::personal_owner. | agent_command_service::reading_rules::review_item
    pub async fn command_reviews(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent: &AgentId,
        after: u64,
        limit: usize,
    ) -> Result<Page<CommandReview>, CommandAdmissionError> {
        if !known(context) {
            return Err(CommandLedgerError::NotFound.into());
        }
        if !review_page(after, limit, MAX_COMMAND_REVIEW_PAGE) {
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
        let owner = authorized
            .snapshot
            .scope(&target)
            .map_err(layer2_core::resource_access::ResourceAccessError::from)?
            .owner;
        if !personal_owner(owner_view(&owner), context.caller.subject.as_str()) {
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
                if !review_item(
                    holder(&envelope.agent_id, &envelope.owner),
                    holder(agent, &owner),
                    work_state(record.status),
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
