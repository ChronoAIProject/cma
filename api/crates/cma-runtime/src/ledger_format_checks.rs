//! Check ledger admission, format version and exact definitions before serving or upgrading.
use crate::filesystem_rules::PathPart;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_format_checks_spec.rs");

/// Retain only the exact sandbox and home pair, using the empty spelling for an unbound home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_owner_rule(sandbox, home, expected, binding, result)))]
pub fn ledger_owner(sandbox: &str, home: &str, expected: &str, binding: Option<&str>) -> bool {
    sandbox == expected && match binding { Some(id) => id == home, None => home == "" }
}

/// An older retained generation can open, a newer generation cannot roll the runtime back.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_epoch_rule(previous, bound, result)))]
pub fn ledger_epoch(previous: u64, bound: u64) -> bool {
    previous <= bound
}

/// The complete normalized component vectors must agree including the root and path length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_root_rule(stored, configured, result)))]
pub fn ledger_root(stored: &[PathPart<'_>], configured: &[PathPart<'_>]) -> bool {
    stored.len() == configured.len()
        && crate::filesystem_rules::path_components_equal(stored, 0, configured, 0, stored.len())
}

/// The exact fresh label is the sole admission for normal opening.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_admission_rule(value, result)))]
pub fn ledger_admission(value: &str) -> bool {
    value == "fresh"
}

/// The detached upgrade requires the requested complete storage UUID and fresh source admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upgrade_identity_rule(observed, requested, admission, result)))]
pub fn upgrade_identity(observed: &[u8], requested: &[u8], admission: &str) -> bool {
    ledger_admission(admission) && crate::enforcement::exact_bytes(observed, requested)
}

/// Only a current private schema can skip the historical conversion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_version_rule(version, result)))]
pub fn current_version(version: i64) -> bool {
    version == 4
}

/// An integrity diagnostic is valid only when SQLite reports its exact success token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_integrity_rule(reply, result)))]
pub fn ledger_integrity(reply: &str) -> bool {
    reply == "ok"
}

/// The twenty-fifth returned private definition is the overflow witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures definition_count_rule(rows, expected, result)))]
pub fn definition_count(rows: usize, expected: Option<usize>) -> bool {
    rows <= 24 && match expected { Some(n) => n == rows, None => true }
}

/// Enforce the name and SQL byte limits independently and inclusively.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures definition_width_rule(name, sql, result)))]
pub fn definition_width(name: usize, sql: usize) -> bool {
    name <= 256 && sql <= 65536
}

/// Current admission requires the runtime application tag, format four and incremental vacuum mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures format_header_rule(application, version, vacuum, result)))]
pub fn format_header(application: i64, version: i64, vacuum: i64) -> bool {
    application == 0x434d4132 && version == 4 && vacuum == 2
}

/// The historical format is exactly version two and imposes no auto-vacuum requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_header_rule(application, version, result)))]
pub fn historical_header(application: i64, version: i64) -> bool {
    application == 0x434d4132 && version == 2
}

/// The object name follows three tokens for unique indexes and two for every other private statement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures definition_column_rule(sql, result)))]
pub fn definition_column(sql: &[u8]) -> usize {
    if crate::enforcement::bytes_at(sql, b"CREATE UNIQUE INDEX", 0) { 3 } else { 2 }
}

/// An ordered schema row binds the complete name and exact DDL including every constraint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures definition_matches_rule(actual, expected, result)))]
pub fn definition_matches(actual: (&str, &str), expected: (&str, &str)) -> bool {
    actual.0 == expected.0 && actual.1 == expected.1
}

/// A historical sample needs a fresh stamp, the exact current generation and the full expected store bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sample_binding_rule(admission, recorded, current, stored, requested, result)))]
pub fn sample_binding(admission: &str, recorded: u64, current: u64, stored: &[u8], requested: &[u8]) -> bool {
    recorded == current && upgrade_identity(stored, requested, admission)
}

/// The application tag must identify this ledger before reading any version or vacuum pragma.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures application_tag_rule(application, result)))]
pub fn application_tag(application: i64) -> bool {
    application == 0x434d4132
}
