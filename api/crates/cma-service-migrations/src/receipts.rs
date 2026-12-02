use super::*;

fn identity(row: &Document, manifest: Manifest, service: &str) -> bool {
    row.get_i32("schema").ok() == Some(SCHEMA)
        && row.get_str("service").ok() == Some(service)
        && row.get_str("migration").ok() == Some(manifest.id)
        && row.get_str("checksum").ok() == Some(manifest.checksum().as_str())
}

pub fn completion_link(row: &Document, manifest: Manifest, service: &str) -> Option<(String, i64)> {
    let attempt = row.get_str("attempt").ok()?.to_owned();
    let fence = row.get_i64("fence").ok()?;
    (identity(row, manifest, service)
        && row.get_str("kind").ok() == Some("completion")
        && !attempt.is_empty()
        && fence > 0)
        .then_some((attempt, fence))
}

pub fn completed_attempt_matches(
    row: &Document,
    manifest: Manifest,
    service: &str,
    attempt: &str,
    fence: i64,
) -> bool {
    identity(row, manifest, service)
        && row.get_str("_id").ok() == Some(attempt)
        && row.get_str("kind").ok() == Some("attempt")
        && row.get_str("outcome").ok() == Some("completed")
        && row.get_i64("fence").ok() == Some(fence)
}
