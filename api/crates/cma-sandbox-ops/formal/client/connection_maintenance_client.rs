use cma_sandbox_ops::agent_worker::connection_maintenance_rules::{
    connection_maintenance, ConnectionMaintenance,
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

}
