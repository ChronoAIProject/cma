use cma_core_store::agent_failure_pacing::discovery_rules::*;
use cma_sandbox_domain::placement::WorkScope;
use vstd::prelude::*;

verus! {

fn a_page_keeps_its_limits_and_placement() {
    let first = startup_page_accepted(1, 200, None);
    let last = startup_page_accepted(200, 200, Some(true));
    let empty = startup_page_accepted(0, 200, None);
    let large = startup_page_accepted(201, 200, None);
    let moved = startup_page_accepted(1, 200, Some(false));
    assert(first && last && !empty && !large && !moved); // checks startup_page_rule with work_discovery_client::a_page_keeps_its_limits_and_placement in work_discovery::a_startup_page_keeps_its_limits_and_placement
}

fn a_row_needs_its_own_scanned_shard() {
    let own: &[u16] = &[9u16];
    let other: &[u16] = &[8u16];
    let scope = WorkScope { member_instance_id: "a", protocol: 1, buckets: own, placement_revision: 4 };
    let row = StartupRow { id: &[97u8], ready_at: &[48u8, 90u8], ready_ms: Some(0), stored_shard: Some(9), sandbox_shard: 9 };
    let exact = startup_row_accepted(&scope, &row);
    let unnamed = startup_row_accepted(&scope, &StartupRow { id: &[], ..row });
    let offset = startup_row_accepted(&scope, &StartupRow { ready_at: &[90u8, 48u8], ..row });
    let undated = startup_row_accepted(&scope, &StartupRow { ready_at: &[], ..row });
    let early = startup_row_accepted(&scope, &StartupRow { ready_ms: Some(-1), ..row });
    let unread = startup_row_accepted(&scope, &StartupRow { ready_ms: None, ..row });
    let wrong = startup_row_accepted(&scope, &StartupRow { stored_shard: Some(8), ..row });
    let absent = startup_row_accepted(&scope, &StartupRow { stored_shard: None, ..row });
    let outside = startup_row_accepted(&WorkScope { member_instance_id: "a", protocol: 1, buckets: other, placement_revision: 4 }, &row);
    assert(exact && !unnamed && !offset && !undated && !early && !unread && !wrong && !absent && !outside); // checks startup_row_rule with work_discovery_client::a_row_needs_its_own_scanned_shard in work_discovery::a_startup_row_needs_its_own_scanned_shard
}

fn due_work_selects_the_due_index() {
    let both = discovery_index(true, true);
    let due = discovery_index(true, false);
    let paced = discovery_index(false, true);
    let none = discovery_index(false, false);
    assert(both == Some(WorkIndex::Due) && due == Some(WorkIndex::Due) && paced == Some(WorkIndex::Paced) && none is None); // checks discovery_index_rule with work_discovery_client::due_work_selects_the_due_index in work_discovery::the_outer_scan_uses_the_index_of_its_first_arm
}

}
