//! Ledger scan and compare-and-set plans over the observed binding.

use super::mongo_authority::AUTHORITY_VERSION;
use super::{NamespaceBinding, SettlementBinding};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_query_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpiredSource<'a> {
    pub kind: &'static str,
    pub authority_version: i64,
    pub state: &'static str,
    pub through_millis: i64,
    pub expiry_operator: &'static str,
    pub after: &'a str,
    pub before: &'static str,
    pub after_operator: &'static str,
    pub before_operator: &'static str,
    pub ascending: i32,
    pub limit: i64,
}

/// Rule — Scan pending source leases for the authority schema, in ascending key order inside
/// the source prefix, with inclusive expiry, exclusive key bounds and the requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expired_source_result(after, now, limit, result)))]
pub fn expired_source(after: Option<&str>, now: i64, limit: i64) -> ExpiredSource<'_> {
    ExpiredSource {
        kind: "source_commit",
        authority_version: AUTHORITY_VERSION,
        state: "delete_pending",
        through_millis: now,
        expiry_operator: "$lte",
        after: after.unwrap_or("source_commit:"),
        before: "source_commit;",
        after_operator: "$gt",
        before_operator: "$lt",
        ascending: 1,
        limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountingScan<'a> {
    pub kind: &'static str,
    pub after: &'a str,
    pub before: &'static str,
    pub after_operator: &'static str,
    pub before_operator: &'static str,
    pub ascending: i32,
    pub limit: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACCOUNTING_LIMIT: i64 = 96;

/// Rule — Account for object charge rows in ascending key order, strictly within the current page's bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accounting_scan_result(after, result)))]
pub fn accounting_scan(after: Option<&str>) -> AccountingScan<'_> {
    AccountingScan {
        kind: "object",
        after: after.unwrap_or("object:"),
        before: "object;",
        after_operator: "$gt",
        before_operator: "$lt",
        ascending: 1,
        limit: ACCOUNTING_LIMIT,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamespaceInstall<'a> {
    pub id: &'static str,
    pub phase: &'static str,
    pub activation: &'a str,
    pub inventory: &'a str,
    pub namespace: &'a str,
    pub namespace_exists: bool,
    pub enable_generations: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVATION_ID: &str = "activation";

/// Rule — Bind an exact ready activation to the same or an absent namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_install_result(binding, result)))]
pub fn namespace_install(binding: NamespaceBinding<'_>) -> NamespaceInstall<'_> {
    NamespaceInstall {
        id: ACTIVATION_ID,
        phase: "ready",
        activation: binding.activation,
        inventory: binding.inventory,
        namespace: binding.namespace,
        namespace_exists: false,
        enable_generations: true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingWrite {
    Enable,
    Scan,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadyBinding<'a> {
    pub id: &'static str,
    pub phase: &'static str,
    pub activation: &'a str,
    pub inventory: &'a str,
    pub namespace: &'a str,
    pub bound_at_millis: i64,
    pub expected_generations: Option<bool>,
}

/// Rule — Updates use the exact ready binding and timestamp. A scan also requires enabled generations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_binding_result(binding, write, result)))]
pub fn ready_binding(binding: SettlementBinding<'_>, write: BindingWrite) -> ReadyBinding<'_> {
    ReadyBinding {
        id: ACTIVATION_ID,
        phase: "ready",
        activation: binding.activation,
        inventory: binding.inventory,
        namespace: binding.namespace,
        bound_at_millis: binding.bound_at_millis,
        expected_generations: if matches!(write, BindingWrite::Scan) {
            Some(true)
        } else {
            None
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialGuard {
    MissingOrInitial(i64),
    Exact(i64),
}

/// Rule — The initial scan position allows an absent or zero serial.
/// Subsequent writes compare the exact previous serial.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures serial_guard_result(expected, result)))]
pub fn serial_guard(expected: Option<i64>) -> SerialGuard {
    match expected {
        None => SerialGuard::MissingOrInitial(0),
        Some(value) => SerialGuard::Exact(value),
    }
}
