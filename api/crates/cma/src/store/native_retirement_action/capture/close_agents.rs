use super::MongoSandboxStore;
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError};
use mongodb::bson::{doc, Document};

pub(in crate::store::native_retirement_action) async fn close_agents(
    store: &MongoSandboxStore,
    scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
    origin: &Origin,
    at: &str,
    lease: &Document,
    mut prefetched: Option<Vec<Document>>,
) -> Result<bool, RetirementApplyError> {
    use crate::store::agent_commands::records::{CommandCutoff, CommandSettlementTarget};
    use crate::store::agent_log_integrity::TransactionLogError;
    use crate::store::agent_log_segments::{
        conversation::{publish_retirement, RetirementPublication},
        read_format,
    };
    use crate::store::agents::read_agent;

    const PAGE_SIZE: u32 = 16;
    let filter = doc! {
        "sandbox_id": origin.sandbox_id.as_str(), "status": {"$ne": "deleted"},
    };
    let mut closed_any = false;
    loop {
        let rows = match prefetched.take() {
            Some(rows) => rows,
            None => scope
                .find_page(&store.agents, filter.clone(), doc! {"_id": 1}, PAGE_SIZE)
                .await
                .map_err(RetirementApplyError::Driver)?,
        };
        let last_page = rows.len() < PAGE_SIZE as usize;
        if !rows.is_empty() {
            closed_any = true;
        }
        for row in rows {
            let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
            crate::store::native_retirement_action::transaction::child_status_fields(
                &row, origin, "deleted",
            )?;
            if !retirement_debt_is_local(&current) {
                return Err(RetirementApplyError::Domain(SandboxStoreError::Conflict));
            }
            let (mut next, mut logs) = crate::sandbox::native_retire::terminal_agent(&current, at)
                .map_err(RetirementApplyError::Domain)?;
            crate::store::agent_conversation_store::checkpoint::finish_published_text(
                &row, &current, &mut next, &mut logs,
            )
            .map_err(RetirementApplyError::Domain)?;
            let retirement = RetirementPublication {
                current: &current,
                next: &next,
                logs: &logs,
                lease: lease.clone(),
            };
            let (fence, event_cursor) = if read_format(&row)
                .map_err(RetirementApplyError::Domain)?
                .is_some()
            {
                publish_retirement(store, scope, retirement)
                    .await
                    .map_err(|error| match error {
                        TransactionLogError::Driver(error) => RetirementApplyError::Driver(error),
                        TransactionLogError::Domain(error) => RetirementApplyError::Domain(error),
                    })?
            } else {
                scope
                    .publish_legacy_retirement(store, &row, retirement)
                    .await?
            };
            scope
                .settle_retired_agent(
                    store,
                    CommandSettlementTarget {
                        previous_agent: &current,
                        op_id: &origin.op_id,
                        op_fence: fence,
                    },
                    CommandCutoff { event_cursor, at },
                    &next,
                    lease,
                )
                .await?;
        }
        if last_page {
            return Ok(closed_any);
        }
    }
}
