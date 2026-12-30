//! Terminal report record and retained pointer writes.

use super::{encode, retirement::VIEW_KIND, Result};
use crate::sandbox_metrics::{Report, ReportStatus};
use mongodb::bson::{doc, Bson, Document};

pub use crate::report_finish_rules::{
    report_finish_counts, report_finish_lifetime, report_finish_plan, ReportFinish,
};

// formal: core — Project the proved completion flag into the Serde report status and completion fields. | report_finish::report_finish_preserves_exact_terminal_writes
pub fn complete_report(report: &mut Report, plan: &ReportFinish) {
    report.status = if plan.complete {
        ReportStatus::Ready
    } else {
        ReportStatus::Failed
    };
    report.report_complete = plan.complete;
}

// formal: no decision — Encode the pointer's exact view ID, revision and active report ID.
pub fn pointer_fence(key: &str, revision: i64, report_id: &str) -> Document {
    doc! {"_id":key,"kind":VIEW_KIND,"revision":revision,"active_id":report_id}
}

// formal: core — Encode the retained terminal state and exact times from report_finish_plan. | report_finish::report_finish_preserves_exact_terminal_writes
pub fn retained_job_write(report: &Report, at: u64, plan: &ReportFinish) -> Result<Vec<Document>> {
    Ok(vec![doc! {"$set":{
        "record":{"$literal":encode(report)?},"state":plan.state,"lease_until":0_i64,
        "reserved_bytes":"$bytes","generated_at":at as i64,
        "retire_after":plan.retired_at.map(|time| time as i64),
    }}])
}

// formal: core — Encode the ordinary terminal plan and retain the already written cache bytes. | report_finish::report_finish_preserves_exact_terminal_writes
pub fn ordinary_job_write(report: &Report, plan: &ReportFinish) -> Result<Vec<Document>> {
    Ok(vec![doc! {"$set":{
        "record":{"$literal":encode(report)?},"state":plan.state,"lease_until":0_i64,
        "reserved_bytes":"$bytes","logical_expires_at":report.expires_at as i64,"expires_at":Bson::Null,
    }}])
}

// formal: core — Encode the result of report_finish_plan and always clear the active pointer. | report_finish::report_finish_preserves_exact_terminal_writes
pub fn pointer_write(plan: &ReportFinish, report: &Report, generation: i64, at: u64) -> Document {
    if plan.publish_pointer {
        doc! {"$set":{"latest_id":&report.report_id,"latest_generation":generation,
        "latest_retain_until":report.expires_at as i64,"generated_at":at as i64},"$unset":{"active_id":""}}
    } else {
        doc! {"$unset":{"active_id":""}}
    }
}

// formal: no decision — Encode the previous ready view filter and exact retirement time.
pub fn previous_view_write(previous: &str, retire_at: u64) -> (Document, Document) {
    (
        doc! {"_id":previous,"kind":VIEW_KIND,"state":"view_ready"},
        doc! {"$set":{"retire_after":retire_at as i64}},
    )
}
