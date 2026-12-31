use cma_core_store::agent_failure_pacing::discovery_rules::*;
use cma_sandbox_domain::placement::WorkScope;
use cma_sandbox_domain::status::AgentStatus;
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

fn a_discovery_reads_only_its_requested_arms() {
    let all = DiscoveryRequest { ordinary: true, paced: true, hints: true, hints_enabled: true, include_claimed: false };
    let both = discovery_plan(&all);
    let due = discovery_plan(&DiscoveryRequest { paced: false, hints: false, include_claimed: true, ..all });
    let paced = discovery_plan(&DiscoveryRequest { ordinary: false, hints_enabled: false, ..all });
    let none = discovery_plan(&DiscoveryRequest { ordinary: false, paced: false, ..all });
    assert(both.arms is Union && both.hints && both.unclaimed_only && due.arms is Due && !due.hints && !due.unclaimed_only && paced.arms is Paced && !paced.hints && none.arms is Empty); // checks discovery_plan_rule with work_discovery_client::a_discovery_reads_only_its_requested_arms in work_discovery::a_discovery_reads_only_its_requested_arms
}

fn a_refusal_holds_only_the_same_step() {
    let ready = RefusedStep { status: AgentStatus::Ready, operation: false, skill: true, first_message: false };
    let skill = cooldown_match(&ready);
    let message = cooldown_match(&RefusedStep { operation: true, skill: false, first_message: true, ..ready });
    let starting = cooldown_match(&RefusedStep { status: AgentStatus::Starting, ..ready });
    let started = cooldown_match(&RefusedStep { status: AgentStatus::Starting, operation: true, ..ready });
    assert(skill.operation is Unchecked && (skill.ready matches Some(step) && step.skill is Exact && step.first_message is NoneOpen) && message.operation is Exact && (message.ready matches Some(step) && step.skill is NoneOpen && step.first_message is Exact) && starting.operation is NotStarting && starting.ready is None && started.operation is Exact); // checks cooldown_match_rule with work_discovery_client::a_refusal_holds_only_the_same_step in work_discovery::a_refusal_holds_only_the_same_step
}

fn a_marker_is_read_only_for_enabled_work() {
    let both = marker_reads(Some(WorkIndex::Paced), true, true);
    let hints = marker_reads(Some(WorkIndex::Due), false, true);
    let park = marker_reads(Some(WorkIndex::Due), true, false);
    let idle = marker_reads(None, true, true);
    assert(both.inspection_park && both.ownership_hints && !hints.inspection_park && hints.ownership_hints && park.inspection_park && !park.ownership_hints && !idle.inspection_park && !idle.ownership_hints); // checks marker_reads_rule with work_discovery_client::a_marker_is_read_only_for_enabled_work in work_discovery::a_marker_is_read_only_for_enabled_work
}

fn an_ended_member_holds_nothing() {
    let page = StartupPageRequest { owned: true, ended: 0, limit: 65535 };
    let live = startup_page_plan(&page);
    let ended = startup_page_plan(&StartupPageRequest { ended: 1, ..page });
    let shared = startup_page_plan(&StartupPageRequest { owned: false, ended: 1, limit: 7 });
    assert(live.lease is Expired && live.custody is OtherInstance && live.rows == 65536 && ended.lease is ExpiredOrEnded && ended.custody is OtherLiveInstance && shared.lease is ExpiredOrEnded && shared.custody is Unchecked && shared.rows == 8); // checks startup_page_plan_rule with work_discovery_client::an_ended_member_holds_nothing in work_discovery_documents::a_startup_page_frees_the_work_of_ended_members
}

fn only_named_owners_are_looked_up() {
    let owners = [Some("a"), None, Some(""), Some("b")];
    let empty = [None, Some("")];
    let slice: &[Option<&str>] = &owners;
    let unnamed: &[Option<&str>] = &empty;
    let named = named_startup_owners(slice);
    let nobody = named_startup_owners(unnamed);
    proof {
        reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("");
        reveal_with_fuel(named_owners, 5);
        assert(slice@.drop_last() =~= seq![Some("a"), None, Some("")]);
        assert(slice@.drop_last().drop_last() =~= seq![Some("a"), None]);
        assert(slice@.drop_last().drop_last().drop_last() =~= seq![Some("a")]);
        assert(slice@.drop_last().drop_last().drop_last().drop_last() =~= seq![]);
        assert(named_owners(slice@) =~= seq!["a"@, "b"@]);
        assert(unnamed@.drop_last() =~= seq![None]);
        assert(unnamed@.drop_last().drop_last() =~= seq![]);
        assert(named_owners(unnamed@).len() == 0);
    }
    assert(named is Some && owner_texts(named->0@) == seq!["a"@, "b"@] && nobody is None); // checks startup_owners_rule with work_discovery_client::only_named_owners_are_looked_up in work_discovery::only_named_startup_owners_are_looked_up
}

}
