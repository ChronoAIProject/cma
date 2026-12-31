//! Command-line orchestration for retained measured usage repairs.

use std::time::Duration;

use crate::measured_repair::MeasuredRepair;
use crate::measured_repair_cli_rules::{
    measured_repair_command, measured_repair_database_name, measured_repair_minute_argument,
    measured_repair_producer, measured_repair_report, MeasuredRepairCommand, MeasuredRepairReport,
};

// formal: core — The clock and external store supply effects after command admission; the command rule takes the original argument strings. | measured_repair_cli_rules::measured_repair_command
pub async fn run_measured_repair_command<Store, E>(
    arguments: &[String],
    mut lookup: impl FnMut(&'static str) -> Result<String, &'static str>,
    open: impl AsyncFnOnce(String, String, String) -> Result<Store, &'static str>,
    repair: impl AsyncFnOnce(Store, MeasuredRepair, bool) -> Result<bool, E>,
) -> Option<Result<MeasuredRepairReport, &'static str>> {
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let parsed = match measured_repair_command(&arguments) {
        MeasuredRepairCommand::Ignore => return None,
        MeasuredRepairCommand::Refused(reason) => return Some(Err(reason)),
        MeasuredRepairCommand::Repair(parsed) => parsed,
    };
    Some(
        async {
            let request = MeasuredRepair {
                source_stream: parsed.source.to_owned(),
                minute: measured_repair_minute_argument(parsed.minute.as_bytes())
                    .ok_or("invalid minute")?,
                evidence_digest: parsed.evidence.to_owned(),
                predecessor_event: parsed.predecessor.to_owned(),
            };
            let name = lookup("CHRONO_MONGODB_DATABASE")?;
            if !measured_repair_database_name(&name) {
                return Err("invalid database name");
            }
            let namespace = lookup("CHRONO_SANDBOX_USAGE_PRODUCER_NAMESPACE")?;
            let issuer = lookup("CHRONO_SANDBOX_USAGE_OWNER_ISSUER")?;
            if !measured_repair_producer(&namespace, &issuer) {
                return Err("invalid producer identity");
            }
            let store = open(name, namespace, issuer).await?;
            let work = tokio::time::timeout(
                Duration::from_secs(60),
                repair(store, request, parsed.apply),
            )
            .await;
            measured_repair_report(work.ok(), parsed.apply)
        }
        .await,
    )
}
