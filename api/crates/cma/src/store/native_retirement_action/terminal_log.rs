//! The legacy Agent terminal append inside the Sandbox retirement seal.
use super::transaction::{child_error, preempt_resource};
use crate::store::agent_log_segments::conversation::RetirementPublication;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::MongoSandboxStore;
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

pub(in crate::store) async fn publish_legacy_agent_retirement(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    retirement: RetirementPublication<'_>,
) -> Result<(u64, u64), ApplyError> {
    let RetirementPublication {
        current,
        next,
        logs,
        lease,
    } = retirement;
    let prepared = prepare_legacy_terminal_log(store, tx, row, current, next, logs).await?;
    let mut fields =
        crate::store::agents::agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    fields.insert(
        "last_seq",
        i64::try_from(next.conversation.last_seq).map_err(child_error)?,
    );
    fields.insert("agent_log_integrity_v1", prepared.integrity);
    let fence = preempt_resource(
        &store.agents,
        tx,
        current.id.as_str(),
        &lease,
        doc! { "$set": fields },
    )
    .await?;
    store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .insert_many(prepared.documents)
        .ordered(true)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    Ok((fence, next.conversation.last_seq))
}

pub(super) async fn prepare_legacy_terminal_log(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    current: &layer2_core::sandbox::Agent,
    next: &layer2_core::sandbox::Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry],
) -> Result<crate::store::agent_log_integrity::PreparedAppend, ApplyError> {
    use crate::store::agent_log_integrity::{
        audit_checkpoint, prepare_append, scan_complete_log_with_session, trusted_summary,
        AppendCapacity, TransactionLogError,
    };
    use crate::store::agent_log_telemetry::ScanCaller;
    let map = |error| match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => ApplyError::Domain(error),
    };
    if crate::store::agent_log_segments::read_format(row)
        .map_err(ApplyError::Domain)?
        .is_some()
    {
        // Do not write a legacy log row for a segmented source.
        return Err(child_error(
            "retirement requires the segmented terminal writer",
        ));
    }
    let (summary, semantic) = match trusted_summary(
        store.logs(),
        current,
        row,
        ScanCaller::CommandReconciliation,
        tx,
        false,
    )
    .await
    .map_err(map)?
    {
        Some(summary) => {
            let semantic = summary
                .semantic()
                .cloned()
                .ok_or_else(|| child_error("terminal log has no semantic checkpoint"))?;
            (summary, semantic)
        }
        None => {
            let mut retained = Vec::new();
            let summary = scan_complete_log_with_session(
                ScanCaller::CommandReconciliation,
                store,
                &current.id,
                current.conversation.last_seq,
                tx,
                |entry| {
                    retained.push(entry);
                    Ok(())
                },
            )
            .await
            .map_err(map)?;
            let semantic = audit_checkpoint(store.logs(), current, &retained, tx)
                .await
                .map_err(map)?;
            (summary, semantic)
        }
    };
    let semantic = semantic
        .after_append(logs, next)
        .map_err(ApplyError::Domain)?;
    prepare_append(
        current,
        &summary,
        logs,
        next.revision,
        semantic,
        AppendCapacity::Delete,
    )
    .map_err(ApplyError::Domain)
}
