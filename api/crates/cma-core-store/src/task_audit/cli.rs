use super::{
    cli_rules::{audit_cli_codec, audit_cli_limits, CliCodec},
    rules::audit_sample_outcome,
    Report, Result, Selection,
};
use std::{future::Future, path::Path, time::Duration};

pub trait AuditArtifactPort: Sync {
    fn read(&self, request: &Path) -> Result<Vec<u8>>;
    fn require_parent(&self, output: &Path) -> Result<()>;
    fn publish(&self, output: &Path, bytes: &[u8]) -> Result<()>;

    fn observe(
        &self,
        selection: &Selection,
        server_selection_timeout: Duration,
        connect_timeout: Duration,
    ) -> impl Future<Output = Result<Report>> + Send;
}

pub struct AuditArtifactSummary {
    pub accepted: u64,
    pub exceptions: usize,
}

// formal: blocked — The private file port, JSON codec, application connection and Tokio timeout execute the original audit limits. | task_audit::cli_rules::audit_cli_limits | task_audit::cli_rules::audit_cli_codec | task_audit::rules::audit_sample_outcome
pub async fn write_audit_artifact(
    port: &impl AuditArtifactPort,
    request: &Path,
    output: &Path,
) -> Result<AuditArtifactSummary> {
    let input = port.read(request)?;
    let selection: Selection =
        audit_cli_codec(CliCodec::Request, serde_json::from_slice(&input).ok())?;
    port.require_parent(output)?;
    let limits = audit_cli_limits();
    let observed = tokio::time::timeout(
        Duration::from_secs(limits.deadline_seconds),
        port.observe(
            &selection,
            Duration::from_secs(limits.server_selection_seconds),
            Duration::from_secs(limits.connect_seconds),
        ),
    )
    .await;
    let report = audit_sample_outcome(observed.ok()).result?;
    let bytes = audit_cli_codec(CliCodec::Report, serde_json::to_vec(&report).ok())?;
    port.publish(output, &bytes)?;
    Ok(AuditArtifactSummary {
        accepted: report.accepted,
        exceptions: report.exceptions.len(),
    })
}
