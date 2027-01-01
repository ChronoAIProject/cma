use cma_core_store::sandbox_transactions::retirement_finish::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn closed_children_come_before_the_change_of_status() {
        let mut agents: Vec<u8> = Vec::new();
        agents.push(1);
        agents.push(2);
        let mut workspaces: Vec<u8> = Vec::new();
        workspaces.push(3);
        let events = sealed_events(agents, workspaces, Some(4));
        assert(events matches Some(events) && events.children == 3 && events.kinds@ =~= seq![1u8, 2, 3, 4]); // checks sealed_events_rule with retirement_finish_client::closed_children_come_before_the_change_of_status in retirement_finish::closed_children_come_before_the_change_of_status
    }

    pub fn only_a_new_retirement_changes_its_status() {
        let changed = seal_status_change(SandboxStatus::Paused);
        let again = seal_status_change(SandboxStatus::Retiring);
        assert(changed == Some((SandboxStatus::Paused, SandboxStatus::Retiring)) && again is None); // checks seal_status_change_rule with retirement_finish_client::only_a_new_retirement_changes_its_status in retirement_finish::only_a_new_retirement_changes_its_status
    }

    pub fn a_waiting_parent_takes_its_seal_along(parent: u8) {
        let along = seal_path(Some(parent));
        let after = seal_path::<u8>(None);
        assert(along == SealPath::WithParent(parent) && after is AfterChildren); // checks seal_path_rule with retirement_finish_client::a_waiting_parent_takes_its_seal_along in retirement_finish::a_waiting_parent_takes_its_seal_along
    }

    pub fn a_waiting_parent_keeps_its_number_and_has_room(fence: Option<u64>, status: SandboxStatus) {
        let kept = merged_parent_guard(fence, status, 4, 3);
        let last = merged_parent_guard(fence, status, i64::MAX - 3, 3);
        let full = merged_parent_guard(fence, status, i64::MAX - 2, 3);
        let negative = merged_parent_guard(fence, status, -1, 3);
        assert(kept == Some((ParentGuard { fence, status, last_event: LastEvent::Exactly(4) }, 5u64)) && last is Some && full is None && negative is None); // checks merged_parent_guard_rule with retirement_finish_client::a_waiting_parent_keeps_its_number_and_has_room in retirement_finish::a_waiting_parent_keeps_its_number_and_has_room
    }

    pub fn a_retiring_parent_must_hold_the_fence_of_the_receipt(fence: u64) {
        let guard = later_parent_guard(fence, 4);
        let refused = later_parent_guard(fence, -1);
        assert(guard == Some(ParentGuard { fence: Some(fence), status: SandboxStatus::Retiring, last_event: LastEvent::Between { least: 0, most: (i64::MAX - 4) as i64 } }) && refused is None); // checks later_parent_guard_rule with retirement_finish_client::a_retiring_parent_must_hold_the_fence_of_the_receipt in retirement_finish::a_retiring_parent_must_hold_the_fence_of_the_receipt
    }

    pub fn the_change_of_status_takes_the_last_number() {
        let first = later_first_event(8, 3);
        let zero = later_first_event(3, 3);
        let before = later_first_event(2, 3);
        assert(first == Some(5u64) && zero is None && before is None); // checks later_first_event_rule with retirement_finish_client::the_change_of_status_takes_the_last_number in retirement_finish::the_change_of_status_takes_the_last_number
    }
}
