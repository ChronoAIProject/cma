use cma_sandbox_ops::agent_worker::connection_maintenance_rules::{
    connection_maintenance, maintenance_migration_refund, maintenance_runtime, ConnectionMaintenance,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_maintenance_rule() {
    let at_revision = connection_maintenance(9, false, 1, Some((9, "migration")), 2);
    let unready = connection_maintenance(0, false, 1, None, 0);
    let last_allowed = connection_maintenance(8, true, 1, Some((9, "migration")), 1);
    let at_limit = connection_maintenance(8, true, 1, Some((9, "migration")), 2);
    let normal = connection_maintenance(0, true, 1, None, u64::MAX);
    let ghost exact = at_revision is Current && unready is Deferred && at_limit is Deferred
        && last_allowed == ConnectionMaintenance::Fresh { desired: 9, origin: Some("migration") }
        && normal == ConnectionMaintenance::Fresh { desired: 1, origin: None };
    assert(exact); // checks connection_maintenance_rule with check_connection_maintenance_rule in retained_connection::connection_maintenance_keeps_revision_and_migration_cap
}


pub fn check_maintenance_runtime_rule() {
    let no_connection = maintenance_runtime(false, false, None);
    let migration = maintenance_runtime(true, true, None);
    let unread = maintenance_runtime(false, true, None);
    let refused = maintenance_runtime(false, true, Some(false));
    let ready = maintenance_runtime(false, true, Some(true));
    let ghost exact = no_connection is Continue && migration is Continue
        && unread is ReadReadiness && refused is Defer && ready is Continue;
    assert(exact); // checks maintenance_runtime_rule with check_maintenance_runtime_rule in retained_connection::connection_maintenance_reads_runtime_before_throttle
}

pub fn check_maintenance_migration_refund_rule() {
    let ordinary = maintenance_migration_refund(false, Some(false));
    let wrote = maintenance_migration_refund(true, Some(true));
    let no_write = maintenance_migration_refund(true, Some(false));
    let failed = maintenance_migration_refund(true, None);
    assert(!ordinary && !wrote && no_write && !failed); // checks maintenance_migration_refund_rule with check_maintenance_migration_refund_rule in retained_connection::connection_migration_refunds_only_the_confirmed_no_write
}

}
