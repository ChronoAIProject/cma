#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_maintenance_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionMaintenance<'a> {
    Current,
    Deferred,
    Fresh {
        desired: u64,
        origin: Option<&'a str>,
    },
}

/// Rule — A current managed context wins before checking eligibility and the
/// two-attempt migration cap. A fresh check takes the original selected revision.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures connection_maintenance_rule(applied, eligible, baseline, migration, attempts, action)))]
pub fn connection_maintenance<'a>(
    applied: u64,
    eligible: bool,
    baseline: u64,
    migration: Option<(u64, &'a str)>,
    attempts: u64,
) -> ConnectionMaintenance<'a> {
    let (desired, origin) = match migration {
        Some((desired, origin)) => (desired, Some(origin)),
        None => (baseline, None),
    };
    if applied >= desired {
        ConnectionMaintenance::Current
    } else if !eligible || (origin.is_some() && attempts >= 2) {
        ConnectionMaintenance::Deferred
    } else {
        ConnectionMaintenance::Fresh { desired, origin }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MaintenanceRuntime {
    ReadReadiness,
    Continue,
    Defer,
}

/// Rule — Only an existing ordinary guidance connection needs readiness.
/// A local negative hint defers ordinary guidance and never defers migration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_runtime_rule(migration, connection, ready, result)))]
pub fn maintenance_runtime(
    migration: bool,
    connection: bool,
    ready: Option<bool>,
) -> MaintenanceRuntime {
    if migration || !connection {
        MaintenanceRuntime::Continue
    } else {
        match ready {
            None => MaintenanceRuntime::ReadReadiness,
            Some(true) => MaintenanceRuntime::Continue,
            Some(false) => MaintenanceRuntime::Defer,
        }
    }
}

/// Rule — An installed migration consumes its attempt before provider IO.
/// Only a successful no-write response releases that same attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_migration_refund_rule(migration, result_value, result)))]
pub fn maintenance_migration_refund(migration: bool, result_value: Option<bool>) -> bool {
    migration && matches!(result_value, Some(false))
}
