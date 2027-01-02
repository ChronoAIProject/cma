use cma_codex_acp::{
    can_install_open_session, carry_open_record, evict_open_record, generation_target,
    loaded_inventory_empty, native_work_blocks_open, needs_loaded_inventory, open_query,
    plan_close_open, plan_finish_open, publish_open_workspace, read_open_record, record_native_result,
    release_open_slot, reserve_open_slot, CompletedOpen, OpenKind, OpenQuery,
    OpenFinish, OpenFinishEvidence, OpenSessionObservation, SessionVersion,
};
use vstd::prelude::*;

verus! {

pub fn queue_capacity_and_release(count: usize, cap: usize) {
    let next = reserve_open_slot(count, cap);
    let last = reserve_open_slot(31, 32);
    let full = reserve_open_slot(32, 32);
    assert((next matches Some(n) ==> n <= cap) && last == Some(32) && full.is_none()); // checks open_slot_rule as open-slot with open_evidence::queue_capacity_and_release in open_queue_counts_and_limits
    let empty = release_open_slot(0);
    let one = release_open_slot(1);
    let loaded = release_open_slot(32);
    assert(empty == 0 && one == 0 && loaded == 31); // checks release_slot_rule as release-slot with open_evidence::queue_capacity_and_release in open_queue_counts_and_limits
}

pub fn generation_binds_only_an_existing_target(kind: OpenKind, target: Option<&str>) {
    let selected = generation_target(kind, target);
    let load = generation_target(OpenKind::Load, Some("retained"));
    let new = generation_target(OpenKind::New, Some("unexpected"));
    assert((selected.is_some() ==> selected == target) && load == Some("retained") && new.is_none()); // checks generation_target_rule as generation-target with open_evidence::generation_binds_only_an_existing_target in open_evidence_binds_native_result
}

pub fn carry_only_the_same_binding() {
    let same = carry_open_record(Some("previous"), "previous");
    let different = carry_open_record(Some("other"), "previous");
    let missing = carry_open_record(None, "previous");
    assert(same && !different && !missing); // checks carry_record_rule as carry-record with open_evidence::carry_only_the_same_binding in open_evidence_binds_native_result
}

pub fn only_idle_native_work_allows_open(count: usize) {
    let concurrent = native_work_blocks_open(count);
    let idle = native_work_blocks_open(0);
    let one = native_work_blocks_open(1);
    assert((!concurrent ==> count == 0) && !idle && one); // checks native_work_blocks_rule as native-work-blocks with open_evidence::only_idle_native_work_allows_open in open_queue_counts_and_limits
}

pub fn retained_open_requires_inventory_without_live_evidence() {
    let load = needs_loaded_inventory(OpenKind::Load, false);
    let carried = needs_loaded_inventory(OpenKind::Resume, true);
    let new = needs_loaded_inventory(OpenKind::New, false);
    assert(load && !carried && !new); // checks inventory_required_rule as inventory-required with open_evidence::retained_open_requires_inventory_without_live_evidence in loaded_inventory_has_no_threads_or_cursor
    let empty = loaded_inventory_empty(Some(0), true);
    let paged = loaded_inventory_empty(Some(0), false);
    let missing = loaded_inventory_empty(None, true);
    let loaded = loaded_inventory_empty(Some(1), true);
    assert(empty && !paged && !missing && !loaded); // checks inventory_empty_rule as inventory-empty with open_evidence::retained_open_requires_inventory_without_live_evidence in loaded_inventory_has_no_threads_or_cursor
}

pub fn native_reply_cannot_replace_requested_session() {
    let matched = record_native_result(None, Some("new"), Some("/repo"), Some("/repo"));
    let changed = record_native_result(Some("old"), Some("new"), Some("/repo"), Some("/other"));
    let missing = record_native_result(Some("old"), None, Some("/repo"), Some("/repo"));
    assert(matched.session == Some("new") && matched.complete && changed.session == Some("old") && !changed.complete && !missing.complete); // checks native_result_rule as native-result with open_evidence::native_reply_cannot_replace_requested_session in open_evidence_binds_native_result
}

pub fn install_does_not_substitute_another_session() {
    let matching = can_install_open_session(Some("kept"), "kept");
    let different = can_install_open_session(Some("kept"), "other");
    let new = can_install_open_session(None, "new");
    assert(matching && !different && new); // checks install_target_rule as install-target with open_evidence::install_does_not_substitute_another_session in open_evidence_binds_native_result
}

pub fn close_records_are_bounded_and_invalidate_the_target() {
    let other = plan_close_open(Some("kept"), "other", 63, 64);
    let closed = plan_close_open(Some("kept"), "kept", 63, 64);
    let full = plan_close_open(Some("kept"), "other", 64, 64);
    assert(other.remember_closed_id && !other.invalidate && closed.remember_closed_id && closed.invalidate && !full.remember_closed_id && full.invalidate); // checks close_open_rule as close-open with open_evidence::close_records_are_bounded_and_invalidate_the_target in open_queue_counts_and_limits
    let room = evict_open_record(31, 32);
    let full = evict_open_record(32, 32);
    assert(!room && full); // checks evict_open_rule as evict-open with open_evidence::close_records_are_bounded_and_invalidate_the_target in open_queue_counts_and_limits
}

pub fn open_publication_requires_native_and_installed_identity() {
    let accepted = publish_open_workspace(CompletedOpen {
        session: Some("thread"), native_session: Some("thread"), requested_generation: Some(3),
        installed_instance: Some(7), binding_cwd: "/repo", carried_cwd: Some("/original"),
        eligible: true, invalid: false, native_complete: true, native_calls: 1, installs: 1,
    }, OpenSessionObservation {
        id: "thread", cwd: Some("/repo"), version: SessionVersion { generation: 3, instance: 7 },
        exists: true, closing: false, closed_during_open: false,
    }, true, false);
    let refused = publish_open_workspace(CompletedOpen {
        session: Some("thread"), native_session: Some("thread"), requested_generation: Some(3),
        installed_instance: Some(7), binding_cwd: "/repo", carried_cwd: Some("/original"),
        eligible: true, invalid: false, native_complete: true, native_calls: 1, installs: 1,
    }, OpenSessionObservation {
        id: "thread", cwd: Some("/repo"), version: SessionVersion { generation: 4, instance: 7 },
        exists: true, closing: false, closed_during_open: false,
    }, true, false);
    assert(accepted == Some("/original") && refused.is_none()); // checks publish_open_rule as publish-open with open_evidence::open_publication_requires_native_and_installed_identity in open_publication_requires_the_installed_session
}

pub fn finish_open_plans_one_probe_and_exact_retained_order(
    order: &[&str], name: &str, other: &str, last: &str,
)
    requires order@ == seq![other, name, last],
        other@ != name@,
        last@ != name@,
{
    let absent = plan_finish_open(OpenFinishEvidence::Absent, true, false, 32, 32, order);
    let unprobed = plan_finish_open(OpenFinishEvidence::Unprobed, true, false, 32, 32, order);
    let missing_binding = plan_finish_open(OpenFinishEvidence::Probed {
        opening: None,
        session: OpenSessionObservation {
            id: name, cwd: Some("/repo"), version: SessionVersion { generation: 3, instance: 7 },
            exists: true, closing: false, closed_during_open: false,
        },
    }, true, false, 32, 32, order);
    let publication = plan_finish_open(OpenFinishEvidence::Probed {
        opening: Some(CompletedOpen {
            session: Some(name), native_session: Some(name), requested_generation: Some(3),
            installed_instance: Some(7), binding_cwd: "/repo", carried_cwd: Some("/original"),
            eligible: true, invalid: false, native_complete: true, native_calls: 1, installs: 1,
        }),
        session: OpenSessionObservation {
            id: name, cwd: Some("/repo"), version: SessionVersion { generation: 3, instance: 7 },
            exists: true, closing: false, closed_during_open: false,
        },
    }, true, false, 32, 32, order);
    proof! {
        reveal_with_fuel(cma_codex_acp::finish_open_prefix, 4);
    }
    let ghost exact_publication = &publication matches OpenFinish::Publish { workspace, evict_front, retain }
        && *workspace == "/original" && *evict_front == Some(0usize) && retain@ == seq![2usize];
    assert(absent is Skip && unprobed is Probe && missing_binding is Skip && exact_publication); // checks finish_open_rule as finish-open with open_evidence::finish_open_plans_one_probe_and_exact_retained_order in finish_open_records_the_exact_plan
}

pub fn query_uses_the_protocol_action_spelling() {
    let support = open_query(Some("support"));
    let current = open_query(Some("current"));
    let read = open_query(Some("read"));
    let unknown = open_query(Some("Read"));
    let missing = open_query(None);
    assert(support == OpenQuery::Support && current == OpenQuery::Current && read == OpenQuery::Read && unknown == OpenQuery::Invalid && missing == OpenQuery::Invalid); // checks open_query_rule as open-query with open_evidence::query_uses_the_protocol_action_spelling in open_query_requires_exact_action_and_binding
    let same = read_open_record("prefix-one", "prefix-one");
    let different = read_open_record("prefix-one", "prefix-two");
    assert(same && !different); // checks read_open_record_rule as read-open-record with open_evidence::query_uses_the_protocol_action_spelling in open_query_requires_exact_action_and_binding
}

}
