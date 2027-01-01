//! Publish a title in a segmented log.

use layer2_core::sandbox::AgentTitleStoreError;
use mongodb::bson::doc;

use super::{
    update::{
        fence_agent, fence_parent, prepare_title, settled_title, CurrentTitle, TitleRows as _,
    },
    TitleEvidence, TitleReceipt, TitleWrite, TitleWritePort, SUPERSEDED,
};
use crate::{
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        read_format,
        transaction_scope::TransactionScope,
        writer_commit::{publish_existing, AggregateUpdate, PublicationInput},
        writer_plan::capacity::AppendCapacity,
    },
    agent_title_state::mutation::TitleMutation,
    agent_titles::write_errors::{map_domain, map_transaction_log, ApplyError},
    CoreStore,
};

/// Write the title, or give nothing for an Agent without a segmented log.
// formal: blocked — Publish the title with its Agent in the transaction of the scope. | Awaited MongoDB driver | read_format names the log; settled_title, fence_parent and fence_agent decide, and only early returns follow. | store::sandbox_mongo_integration_tests::agent_title_tests::concurrent_claim_takeover_and_completion_are_fenced_once
pub(super) async fn write<P: TitleWritePort>(
    store: &CoreStore,
    port: &P,
    mutation: &TitleMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<TitleWrite>, ApplyError> {
    let logs = port.logs();
    let id = mutation.id().as_str();
    let Some(row) = scope.find_row(logs.agents, doc! {"_id": id}).await? else {
        return Ok(None);
    };
    if read_format(&row).map_err(map_domain)?.is_none() {
        return Ok(None);
    }
    let current = CurrentTitle::read::<P::Reads>(row)?;
    if let Some(outcome) = settled_title(mutation, &current) {
        return Ok(Some(TitleWrite::Settled(outcome)));
    }
    if !fence_parent::<P>(store, mutation, &current, scope).await? {
        return Ok(Some(SUPERSEDED));
    }
    let change = prepare_title(mutation, &current)?;
    let Some(filter) = fence_agent(port, mutation, &current, scope).await? else {
        return Ok(Some(SUPERSEDED));
    };
    // Completion fields bind the exact original claim or user operation token.
    // They are allocated before retry and exclude the changing Agent head.
    let operation = PublicationIdentity {
        key: format!(
            "title:{}",
            layer2_core::profiles::content_digest(&change.completion)
                .map_err(|_| ApplyError::Domain(AgentTitleStoreError::Corrupt))?
        ),
        fingerprint: publication::request_digest(&(mutation.id(), &change.completion))
            .map_err(map_domain)?,
        appended_at: mutation.set_at().into(),
    };
    let recorded = publish_existing(
        logs,
        scope,
        PublicationInput {
            operation: &operation,
            current: &current.agent,
            next: &change.next,
            logs: std::slice::from_ref(&change.entry),
            capacity: AppendCapacity::Normal,
            result_digest: publication::result_digest(&(
                &change.next,
                &change.entry,
                &change.completion,
            ))
            .map_err(map_domain)?,
        },
        AggregateUpdate {
            filter,
            fields: change.fields,
        },
    )
    .await
    .map_err(map_transaction_log)?;
    Ok(Some(TitleWrite::Written(Box::new(TitleReceipt {
        outcome: mutation.success_outcome(),
        evidence: TitleEvidence::Segmented(Box::new(recorded)),
    }))))
}
