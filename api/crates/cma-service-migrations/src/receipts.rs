use mongodb::bson::Document;

use super::{Manifest, SCHEMA};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

// formal: core — Read the typed receipt schema, service, migration and checksum fields for the identity decision. | receipts::matches_receipt_identity
fn identity(row: &Document, manifest: Manifest, service: &str) -> bool {
    matches_receipt_identity(
        row.get_i32("schema").ok() == Some(SCHEMA),
        row.get_str("service").ok() == Some(service),
        row.get_str("migration").ok() == Some(manifest.id),
        row.get_str("checksum").ok() == Some(manifest.checksum().as_str()),
    )
}

// formal: core — Read the typed completion link and return its original values when accepted. | receipts::accepts_completion_link
pub fn completion_link(row: &Document, manifest: Manifest, service: &str) -> Option<(String, i64)> {
    let attempt = row.get_str("attempt").ok()?.to_owned();
    let fence = row.get_i64("fence").ok()?;
    accepts_completion_link(
        identity(row, manifest, service),
        row.get_str("kind").ok() == Some("completion"),
        !attempt.is_empty(),
        fence,
    )
    .then_some((attempt, fence))
}

// formal: core — Decode the attempt identity, tags and fence for the link decision. | receipts::matches_completed_attempt
pub fn completed_attempt_matches(
    row: &Document,
    manifest: Manifest,
    service: &str,
    attempt: &str,
    fence: i64,
) -> bool {
    matches_completed_attempt(
        identity(row, manifest, service),
        row.get_str("_id").ok() == Some(attempt),
        row.get_str("kind").ok() == Some("attempt"),
        row.get_str("outcome").ok() == Some("completed"),
        row.get_i64("fence").ok(),
        fence,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::receipt_identity_rule(schema_matches, service_matches, migration_matches, checksum_matches, result)))]
pub fn matches_receipt_identity(
    schema_matches: bool,
    service_matches: bool,
    migration_matches: bool,
    checksum_matches: bool,
) -> bool {
    schema_matches && service_matches && migration_matches && checksum_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::completion_link_rule(identity_matches, is_completion, has_attempt, fence, result)))]
pub fn accepts_completion_link(
    identity_matches: bool,
    is_completion: bool,
    has_attempt: bool,
    fence: i64,
) -> bool {
    identity_matches && is_completion && has_attempt && fence > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::completed_attempt_rule(identity_matches, id_matches, is_attempt, is_completed, stored_fence, fence, result)))]
pub fn matches_completed_attempt(
    identity_matches: bool,
    id_matches: bool,
    is_attempt: bool,
    is_completed: bool,
    stored_fence: Option<i64>,
    fence: i64,
) -> bool {
    identity_matches
        && id_matches
        && is_attempt
        && is_completed
        && match stored_fence {
            Some(value) => value == fence,
            None => false,
        }
}
