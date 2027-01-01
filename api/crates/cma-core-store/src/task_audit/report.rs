use super::rules::{
    audit_counter_next, audit_metrics_incomplete, audit_observed_age, audit_report_class,
    audit_report_entry, AuditReportClass,
};
use super::Selection;
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use serde::Serialize;
use std::{collections::BTreeMap, fmt::Write};

const RESULTS: [&str; 10] = [
    "unfinished",
    "verified_terminal",
    "receipt_terminal",
    "status_mismatch",
    "duplicate_admission",
    "duplicate_terminal",
    "evidence_missing",
    "evidence_invalid",
    "evidence_unavailable",
    "evidence_deferred",
];
#[derive(Serialize)]
pub struct Entry {
    pub command_id: String,
    pub agent_id: Option<String>,
    pub admitted_at: Option<String>,
    pub status: Option<&'static str>,
    pub age_seconds: Option<u64>,
    pub overdue: bool,
    pub result: &'static str,
}
// Identifiers appear only in an explicitly requested private exception artifact.
impl Entry {
    // formal: core — Apply the exact terminal classification. | task_audit::rules::audit_report_class
    pub fn has_terminal(&self) -> bool {
        matches!(audit_report_class(self.result), AuditReportClass::Terminal)
    }

    // formal: no decision — Construct the fixed invalid-record entry for the supplied command.
    pub fn invalid(id: &str) -> Self {
        Self {
            command_id: id.into(),
            agent_id: None,
            admitted_at: None,
            status: None,
            age_seconds: None,
            overdue: false,
            result: "invalid_record",
        }
    }
    // formal: blocked — Read the admission clock for the proved age rule and keep the command's identity and status. | Layer 2 RFC3339 parser | Decided by task_audit::rules::audit_observed_age. | task_audit::a_command_entry_keeps_its_status_and_age
    pub fn from_command(command: &AdmittedAgentCommand, observed: u64) -> Self {
        let at = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap();
        let age = audit_observed_age(at, observed);
        let status = match command.status {
            layer2_core::sandbox::agent_io::AgentResponseStatus::Queued => "queued",
            layer2_core::sandbox::agent_io::AgentResponseStatus::InProgress => "in_progress",
            layer2_core::sandbox::agent_io::AgentResponseStatus::WaitingAction => "waiting_action",
            layer2_core::sandbox::agent_io::AgentResponseStatus::Completed => "completed",
            layer2_core::sandbox::agent_io::AgentResponseStatus::Failed => "failed",
            layer2_core::sandbox::agent_io::AgentResponseStatus::Cancelled => "cancelled",
        };
        Self {
            command_id: command.receipt.envelope.command_id.as_str().into(),
            agent_id: Some(command.receipt.envelope.agent_id.as_str().into()),
            admitted_at: Some(command.receipt.admitted_at.clone()),
            status: Some(status),
            age_seconds: Some(age),
            overdue: false,
            result: "unfinished",
        }
    }
}
#[derive(Serialize)]
pub struct Report {
    format: &'static str,
    selection: Selection,
    from: u64,
    to: u64,
    observed: u64,
    pub operation_time_watermark: Option<(u32, u32)>,
    pub accepted: u64,
    pub classes: BTreeMap<&'static str, u64>,
    statuses: BTreeMap<&'static str, u64>,
    pub overdue: u64,
    oldest_unfinished_age: u64,
    pub exceptions: Vec<Entry>,
    writes: bool,
}
impl Report {
    // formal: no decision — Bind the observed cohort to empty counters.
    pub fn new(selection: Selection, from: u64, to: u64, observed: u64, accepted: u64) -> Self {
        Self {
            format: "cma-message-task-audit-v1",
            selection,
            from,
            to,
            observed,
            operation_time_watermark: None,
            accepted,
            classes: BTreeMap::new(),
            statuses: BTreeMap::new(),
            overdue: 0,
            oldest_unfinished_age: 0,
            exceptions: Vec::new(),
            writes: false,
        }
    }
    // formal: blocked — Apply the exact counter and exception plans. | BTreeMap entries and Vec | Decided by task_audit::rules::audit_counter_next and task_audit::rules::audit_report_entry. | task_audit::report_increments_each_present_bucket_and_preserves_the_counter_limit
    pub fn push(&mut self, entry: Entry) {
        update_count(self.classes.entry(entry.result).or_default(), true);
        if let Some(status) = entry.status {
            update_count(self.statuses.entry(status).or_default(), true);
        }
        update_count(&mut self.overdue, entry.overdue);
        let plan = audit_report_entry(
            audit_report_class(entry.result),
            entry.overdue,
            entry.age_seconds,
            self.oldest_unfinished_age,
        );
        self.oldest_unfinished_age = plan.oldest_unfinished_age;
        if plan.exception {
            self.exceptions.push(entry);
        }
    }
    // formal: blocked — Render the original metric labels and exact exceptional-class determination. | BTreeMap and std::fmt::Write | Decided by task_audit::rules::audit_metrics_incomplete. | task_audit::report_selects_exceptions_and_ignores_terminal_ages
    pub fn metrics(&self) -> String {
        let mut text = String::new();
        for (name, value) in [
            ("from_timestamp_seconds", self.from),
            ("to_timestamp_seconds", self.to),
            ("observed_timestamp_seconds", self.observed),
            ("accepted_tasks", self.accepted),
            ("unfinished_oldest_age_seconds", self.oldest_unfinished_age),
            ("overdue_threshold_seconds", self.selection.overdue_seconds),
            ("overdue_tasks", self.overdue),
            (
                "classification_complete",
                u64::from(
                    !self
                        .classes
                        .iter()
                        .any(|(key, count)| audit_metrics_incomplete(key, *count)),
                ),
            ),
        ] {
            writeln!(text, "cma_task_cohort_{name}{{window=\"release\"}} {value}").unwrap();
        }
        for result in RESULTS.into_iter().chain(["invalid_record"]) {
            writeln!(
                text,
                "cma_task_cohort_audit_tasks{{window=\"release\",result=\"{result}\"}} {}",
                self.classes.get(result).unwrap_or(&0)
            )
            .unwrap();
        }
        for status in [
            "queued",
            "in_progress",
            "waiting_action",
            "completed",
            "failed",
            "cancelled",
        ] {
            writeln!(
                text,
                "cma_task_cohort_tasks{{window=\"release\",status=\"{status}\"}} {}",
                self.statuses.get(status).unwrap_or(&0)
            )
            .unwrap();
        }
        text
    }
}

// formal: core — Use the exact checked count for representable inputs and the existing Rust addition on overflow. | task_audit::rules::audit_counter_next
pub(super) fn update_count(count: &mut u64, increment: bool) {
    // Report::push previously used +=. Keep its active build profile's
    // overflow behavior for callers that supply a pre-populated counter.
    *count = audit_counter_next(*count, increment).unwrap_or_else(|| *count + 1);
}
