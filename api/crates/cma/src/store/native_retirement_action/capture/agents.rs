//! Close the admitted Agent cohort in the parent seal's session.
use super::super::{prepare_terminal_log, transaction};
use super::{invalid, RetirementApplyError};
use crate::store::{outbox_debts::Origin, MongoSandboxStore};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(in crate::store::native_retirement_action) async fn close_agents(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    lease: &Document,
) -> Result<(), RetirementApplyError> {
    use crate::store::agent_commands::records::{
        CommandCutoff, CommandSettlementTarget, Interrupted,
    };
    use crate::store::agents::read_agent;
    use crate::store::sandbox_events::append_in_transaction;
    use layer2_core::sandbox::{store::retirement_debt_is_local, SandboxEventKind};

    let mut agents = store
        .agents
        .find(doc! {
            "sandbox_id": origin.sandbox_id.as_str(), "status": {"$ne": "deleted"},
        })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?;
    while let Some(row) = agents
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(RetirementApplyError::Driver)?
    {
        let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
        transaction::child_status_fields(&row, origin, "deleted")?;
        // The seal cannot absorb cleanup owned by an independent obligation.
        if !retirement_debt_is_local(&current) {
            return Err(RetirementApplyError::Domain(SandboxStoreError::Conflict));
        }
        let (mut next, mut logs) = crate::sandbox::native_retire::terminal_agent(&current, at)
            .map_err(RetirementApplyError::Domain)?;
        crate::store::agent_conversation_store::checkpoint::finish_published_text(
            &row, &current, &mut next, &mut logs,
        )
        .map_err(RetirementApplyError::Domain)?;
        let prepared = prepare_terminal_log(store, tx, &row, &current, &next, &logs).await?;
        let mut fields = crate::store::agents::agent_replacement_fields(&next)
            .map_err(RetirementApplyError::Domain)?;
        fields.insert(
            "last_seq",
            i64::try_from(next.conversation.last_seq).map_err(invalid)?,
        );
        fields.insert("agent_log_integrity_v1", prepared.integrity);
        let fence = transaction::preempt_resource(
            &store.agents,
            tx,
            current.id.as_str(),
            lease,
            doc! { "$set": fields },
        )
        .await?;
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_many(prepared.documents)
            .ordered(true)
            .session(&mut *tx)
            .await
            .map_err(RetirementApplyError::Driver)?;
        store
            .settle_unfinished(
                tx,
                CommandSettlementTarget {
                    previous_agent: &current,
                    op_id: &origin.op_id,
                    op_fence: fence,
                },
                CommandCutoff {
                    event_cursor: next.conversation.last_seq,
                    at,
                },
                Interrupted,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    RetirementApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(error) => invalid(error),
            })?;
        append_in_transaction(
            store,
            tx,
            &origin.sandbox_id,
            at.into(),
            SandboxEventKind::AgentDeleted {
                agent_id: current.id,
            },
        )
        .await?;
    }
    Ok(())
}
