//! Exact JSON member names and values for a Home Backup catalog snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("catalog_snapshot_wire_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CatalogJsonField<T> {
    Literal(&'static str),
    Observed(T),
}

/// Preserve the exact wire fields and their original snapshot values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_identity_rule(source_revision_claim, executable_sha256, result)))]
pub fn catalog_snapshot_identity<T>(
    source_revision_claim: T,
    executable_sha256: T,
) -> [(&'static str, CatalogJsonField<T>); 2] {
    [
        (
            "source_revision_claim",
            CatalogJsonField::Observed(source_revision_claim),
        ),
        (
            "executable_sha256",
            CatalogJsonField::Observed(executable_sha256),
        ),
    ]
}

/// Preserve the exact wire fields and their original snapshot values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_stamp_rule(time, increment, session_sha256, scope_sha256, result)))]
pub fn catalog_snapshot_stamp<T>(
    time: T,
    increment: T,
    session_sha256: T,
    scope_sha256: T,
) -> [(&'static str, CatalogJsonField<T>); 4] {
    [
        ("time", CatalogJsonField::Observed(time)),
        ("increment", CatalogJsonField::Observed(increment)),
        ("session_sha256", CatalogJsonField::Observed(session_sha256)),
        ("scope_sha256", CatalogJsonField::Observed(scope_sha256)),
    ]
}

/// Preserve the exact wire fields and their original snapshot values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_collection_fields_rule(rows, count, pages, eof, result)))]
pub fn catalog_snapshot_collection_fields<T>(
    rows: T,
    count: T,
    pages: T,
    eof: T,
) -> [(&'static str, CatalogJsonField<T>); 4] {
    [
        ("rows", CatalogJsonField::Observed(rows)),
        ("count", CatalogJsonField::Observed(count)),
        ("pages", CatalogJsonField::Observed(pages)),
        ("eof", CatalogJsonField::Observed(eof)),
    ]
}

/// Preserve the exact wire fields and their original snapshot values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_payload_rule(run_id, identity, observed_start, observed_end, snapshot, page_size, collections, result)))]
pub fn catalog_snapshot_payload<T>(
    run_id: T,
    identity: T,
    observed_start: T,
    observed_end: T,
    snapshot: T,
    page_size: T,
    collections: T,
) -> [(&'static str, CatalogJsonField<T>); 11] {
    [
        (
            "format",
            CatalogJsonField::Literal("home-backup-catalog-payload-v1"),
        ),
        ("source_kind", CatalogJsonField::Literal("mongo_snapshot")),
        ("run_id", CatalogJsonField::Observed(run_id)),
        ("identity", CatalogJsonField::Observed(identity)),
        (
            "provenance",
            CatalogJsonField::Literal("operator_claim_requires_external_verification"),
        ),
        ("observed_start", CatalogJsonField::Observed(observed_start)),
        ("observed_end", CatalogJsonField::Observed(observed_end)),
        ("snapshot", CatalogJsonField::Observed(snapshot)),
        (
            "scope",
            CatalogJsonField::Literal("all_records_in_three_collections"),
        ),
        ("page_size", CatalogJsonField::Observed(page_size)),
        ("collections", CatalogJsonField::Observed(collections)),
    ]
}

/// Preserve the exact wire fields and their original snapshot values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_snapshot_envelope_rule(payload_sha256, payload_json, result)))]
pub fn catalog_snapshot_envelope<T>(
    payload_sha256: T,
    payload_json: T,
) -> [(&'static str, CatalogJsonField<T>); 3] {
    [
        (
            "format",
            CatalogJsonField::Literal("home-backup-catalog-export-v1"),
        ),
        ("payload_sha256", CatalogJsonField::Observed(payload_sha256)),
        ("payload_json", CatalogJsonField::Observed(payload_json)),
    ]
}
