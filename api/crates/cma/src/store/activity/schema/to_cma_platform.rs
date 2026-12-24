//! Definitions that move to `cma-platform`.

use super::*;

pub(in super::super) async fn inspect(
    database: &Database,
    retention: Duration,
) -> Result<Assessment<PageIndexes>, SchemaFinding> {
    let mut assessment = Assessment::default();
    let Some(existing) = inspect_collection(database, super::super::ACTIVITY).await? else {
        assessment.findings.insert(SchemaFinding::MissingCollection);
        return Ok(assessment);
    };
    match migrations::missing_activity_indexes(&existing) {
        Ok(pending) if pending.is_empty() => {}
        Ok(_) => {
            assessment.findings.insert(SchemaFinding::MissingQueryIndex);
        }
        Err(_) => {
            assessment
                .findings
                .insert(SchemaFinding::DefinitionMismatch);
        }
    }
    if let Some(finding) = ttl_finding(&existing, retention) {
        assessment.findings.insert(finding);
    }
    match migrations::activity_audit_index::ready(&existing) {
        Ok(ready) => assessment.capability.audit = ready,
        Err(_) => {
            assessment
                .findings
                .insert(SchemaFinding::DefinitionMismatch);
        }
    }
    assessment.capability.global = migrations::activity_page_index_ready(&existing);
    Ok(assessment)
}
