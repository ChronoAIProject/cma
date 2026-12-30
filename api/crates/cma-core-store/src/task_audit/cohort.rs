//! Admission cohort and evidence for the application's pinned read-only snapshot.
use super::{
    cohort_rules::{
        audit_cohort_charge, audit_cohort_command, audit_cohort_count, audit_cohort_exhausted,
        audit_cohort_page, audit_cohort_row_id, audit_cohort_row_unique, audit_cohort_timestamp,
        CohortBudget, CohortCommand,
    },
    rules::audit_overdue,
    undispatched, AuditEvidencePort, Entry, Phase, Report, Result, SampleTiming, Selection,
};
use crate::CoreStore;
use futures_util::TryStreamExt;
use layer2_core::{sandbox::agent_io::AdmittedAgentCommand, AgentId};
use mongodb::{bson::Document, options::Hint, ClientSession};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, UNIX_EPOCH},
};

impl CoreStore {
    // formal: blocked — The MongoDB cursor, BSON and collection reads follow the exact query/limit plan; the ordered sets report prior membership to the rules. | task_audit::cohort_rules::audit_cohort_page | task_audit::cohort_rules::audit_cohort_count | task_audit::cohort_rules::audit_cohort_charge | task_audit::cohort_rules::audit_cohort_timestamp | task_audit::cohort_rules::audit_cohort_row_id | task_audit::cohort_rules::audit_cohort_row_unique | task_audit::cohort_rules::audit_cohort_command | task_audit::cohort_rules::audit_cohort_exhausted
    pub async fn read_task_audit(
        &self,
        port: &impl AuditEvidencePort,
        selection: &Selection,
        (from, to): (u64, u64),
        observed: u64,
        session: &mut ClientSession,
        timing: &mut SampleTiming,
    ) -> Result<Report> {
        let stamp = |at| layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(at));
        let lower = stamp(from);
        let upper = stamp(to);
        let page = audit_cohort_page(&lower, &upper);
        let mut range = Document::new();
        range.insert(page.lower_op, page.lower);
        range.insert(page.upper_op, page.upper);
        let mut filter = Document::new();
        filter.insert(page.admitted_field, range);
        filter.insert(page.command_field, page.command_type);
        let max_time = Duration::from_millis(page.max_ms);
        let commands = self.command_rows();
        timing.enter(Phase::AdmissionCount);
        let accepted = commands
            .count_documents(filter.clone())
            .hint(Hint::Name(page.index.into()))
            .limit(page.limit)
            .max_time(max_time)
            .session(&mut *session)
            .await
            .map_err(|_| "database")?;
        if !audit_cohort_count(accepted) {
            return Err("budget");
        }
        timing.enter(Phase::AdmissionCursor);
        let mut order = Document::new();
        order.insert(page.admitted_field, page.sort_order);
        order.insert(page.tie_breaker, page.sort_order);
        let mut cursor = commands
            .find(filter)
            .sort(order)
            .hint(Hint::Name(page.index.into()))
            .limit(page.limit as i64)
            .batch_size(page.batch_size)
            .max_time(max_time)
            .session(&mut *session)
            .await
            .map_err(|_| "database")?;
        let mut entries = Vec::new();
        let mut dispatched: BTreeMap<AgentId, Vec<(usize, AdmittedAgentCommand)>> = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut budget = CohortBudget { rows: 0, bytes: 0 };
        loop {
            let row = {
                cursor
                    .stream(&mut *session)
                    .try_next()
                    .await
                    .map_err(|_| "database")?
            };
            let Some(row) = row else {
                break;
            };
            let bytes = mongodb::bson::serialize_to_vec(&row)
                .map_err(|_| "invalid_snapshot")?
                .len();
            budget = audit_cohort_charge(budget, bytes).ok_or("budget")?;
            let id = audit_cohort_row_id(row.get_str("_id").ok()).ok_or("invalid_snapshot")?;
            audit_cohort_row_unique(ids.insert(id.to_owned()))?;
            let mut entry = Entry::invalid(id);
            if let Ok(command) = crate::agent_commands::records::read(&row) {
                let at = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at);
                if !audit_cohort_timestamp(from, to, at) {
                    return Err("invalid_snapshot");
                }
                entry = Entry::from_command(&command, observed);
                let identity = (command.scope(), command.key_sha256.clone());
                match audit_cohort_command(keys.insert(identity), command.work.dispatch.is_some()) {
                    CohortCommand::Report(label) => entry.result = label,
                    CohortCommand::Undispatched => entry.result = undispatched(&command),
                    CohortCommand::Observe => {
                        dispatched
                            .entry(command.receipt.envelope.agent_id.clone())
                            .or_default()
                            .push((entries.len(), command));
                    }
                }
            }
            entries.push(entry);
        }
        if !audit_cohort_exhausted(accepted, budget.rows) {
            return Err("invalid_snapshot");
        }
        // Keep admission order in the private report while sharing each Agent's
        // evidence reads inside the same read-only snapshot.
        timing.enter(Phase::TerminalEvidence);
        for (agent_id, commands) in dispatched {
            self.classify_audit_agent(port, &agent_id, &commands, &mut entries, session)
                .await?;
        }
        timing.enter(Phase::ReportAssembly);
        let mut report = Report::new(selection.clone(), from, to, observed, accepted);
        for mut entry in entries {
            entry.overdue =
                audit_overdue(entry.result, entry.age_seconds, selection.overdue_seconds);
            report.push(entry);
        }
        report.operation_time_watermark =
            session.operation_time().map(|at| (at.time, at.increment));
        Ok(report)
    }
}
