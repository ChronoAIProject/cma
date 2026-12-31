use super::{invalid, Agent, Document, GuardedWriteError, MongoSandboxStore};
use crate::store::agent_log_integrity::{scan_complete_log_with_policy, IntegrityFailurePolicy};
use crate::store::agent_log_segments::{self, LogRange};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_worker_transaction::persistence::startup_log_error;
use crate::store::sandbox_mongo::record_bson;
use layer2_core::sandbox::store::{AgentStartupClaim, MAX_PAGE_SIZE};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentTitleSource};

pub(super) async fn matches(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let claimed = &claim.agent;
    let after = claimed.conversation.last_seq;
    let through = current.conversation.last_seq;
    if through <= after
        || current.revision.checked_sub(claimed.revision) != Some(through - after)
        || current.conversation.first_message != claimed.conversation.first_message
    {
        return Ok(false);
    }

    let mut expected = claimed.clone();
    expected.title.clone_from(&current.title);
    expected.updated_at.clone_from(&current.updated_at);
    expected.revision = current.revision;
    expected.conversation.last_seq = through;
    if claimed.work.resolved_skills.is_none()
        && super::super::startup_open::matches_new_skill_pin(row, current, claim)
            .map_err(invalid)?
    {
        expected
            .work
            .resolved_skills
            .clone_from(&current.work.resolved_skills);
    }
    if record_bson(&expected).map_err(invalid)? != record_bson(current).map_err(invalid)? {
        return Ok(false);
    }

    let mut title_only = true;
    let mut check = |entry: AgentLogEntry| {
        if entry.seq > after {
            title_only &= entry.agent_id == current.id
                && matches!(&entry.kind, AgentLogKind::TitleSet { title, source }
                    if source == AgentTitleSource::User.as_str()
                        && (entry.seq < through
                            || (current.title.as_ref() == Some(title)
                                && current.updated_at == entry.appended_at)));
        }
        Ok(())
    };

    if agent_log_segments::read_format(row)
        .map_err(invalid)?
        .is_some()
    {
        let head = agent_log_segments::read_head(store.logs(), row, session, false)
            .await
            .map_err(startup_log_error)?;
        let mut cursor = after;
        while cursor < through {
            agent_log_segments::visit_range(
                store.logs(),
                &head,
                LogRange {
                    after: cursor,
                    through,
                    limit: MAX_PAGE_SIZE,
                },
                session,
                false,
                &mut check,
            )
            .await
            .map_err(startup_log_error)?;
            cursor = cursor.saturating_add(u64::from(MAX_PAGE_SIZE));
        }
    } else {
        scan_complete_log_with_policy(
            ScanCaller::Other,
            store,
            &current.id,
            through,
            session,
            IntegrityFailurePolicy::ReportOnly,
            check,
        )
        .await
        .map_err(startup_log_error)?;
    }
    Ok(title_only)
}
