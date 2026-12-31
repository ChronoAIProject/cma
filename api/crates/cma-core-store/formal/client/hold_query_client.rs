use cma_core_store::agent_failure_pacing::ownership::query_rules::*;
use cma_core_store::agent_failure_pacing::ownership::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn only_an_unread_hint_warns() {
    let unread = hint_event_level("unavailable");
    let held = hint_event_level("held");
    proof { reveal_strlit("unavailable"); reveal_strlit("held"); assert("unavailable"@.len() != "held"@.len()); }
    assert(unread is Warn && held is Debug); // checks hint_event_level_rule with hold_query_client::only_an_unread_hint_warns in ownership_hold::a_reported_hint_names_only_its_fixed_fields
}

fn a_text_is_compared_with_its_own_column() {
    let columns = hold_texts();
    proof { assert(compares_text(columns@, HoldText::Sandbox) && compares_text(columns@, HoldText::RuntimeId)); }
    assert((exists |i: int| 0 <= i < columns@.len() && (#[trigger] columns@[i]).key@ == "sandbox"@ && columns@[i].stored@ == "$record.sandbox_id"@) && (exists |i: int| 0 <= i < columns@.len() && (#[trigger] columns@[i]).key@ == "runtime_id"@ && columns@[i].stored@ == "$_ownership_retry_parent.record.runtime.runtime_id"@)); // checks hold_texts_rule with hold_query_client::a_text_is_compared_with_its_own_column in ownership_hold::the_query_compares_every_key_field
}

fn only_two_missing_numbers_are_zero() {
    let columns = hold_numbers();
    proof { assert(compares_number(columns@, HoldNumber::Attempts) && compares_number(columns@, HoldNumber::CommandGeneration) && compares_number(columns@, HoldNumber::HighWater)); }
    assert((exists |i: int| 0 <= i < columns@.len() && (#[trigger] columns@[i]).field is Attempts && !columns@[i].missing_is_zero && columns@[i].to == 0xffff_ffff) && (exists |i: int| 0 <= i < columns@.len() && (#[trigger] columns@[i]).field is CommandGeneration && columns@[i].missing_is_zero && columns@[i].long_only) && (exists |i: int| 0 <= i < columns@.len() && (#[trigger] columns@[i]).field is HighWater && columns@[i].missing_is_zero && !columns@[i].long_only)); // checks hold_numbers_rule with hold_query_client::only_two_missing_numbers_are_zero in ownership_hold::the_query_compares_every_key_field
}

fn a_runtime_may_leave_out_two_fields() {
    let columns = hold_optional();
    assert(columns.boot@ == "boot_id"@ && columns.provision@ == "provision_generation"@ && columns.missing_is_null && columns.provision_from == 1); // checks hold_optional_rule with hold_query_client::a_runtime_may_leave_out_two_fields in ownership_hold::the_query_compares_every_key_field
}

fn the_joined_row_is_the_parent_of_the_agent() {
    let join = parent_join();
    assert(join.row_id.parent@ == "$_ownership_retry_parent._id"@ && join.row_id.other@ == "$record.sandbox_id"@ && join.record_owner.other@ == "$record.owner"@ && join.revision_from == 1 && join.agent_absent@[1]@ == "deleted_at"@); // checks parent_join_rule with hold_query_client::the_joined_row_is_the_parent_of_the_agent in ownership_hold::the_query_joins_only_the_exact_quiet_parent
}

fn lifecycle_work_keeps_its_name() {
    let capture = lifecycle_name(LifecycleWork::CheckpointCapture);
    let recovery = lifecycle_name(LifecycleWork::UnpublishedRecovery);
    assert(capture@ == "checkpoint_capture"@ && recovery@ == "unpublished_recovery"@); // checks lifecycle_name_rule with hold_query_client::lifecycle_work_keeps_its_name in ownership_hold::the_query_joins_only_the_exact_quiet_parent
}

fn lifecycle_work_or_an_open_archive_ends_the_hold() {
    let parent = quiet_parent();
    let quiet = HoldSandbox {
        id: "a", owner: "a", status: SandboxStatus::Active, runtime: true, operation: false, checkpoint_capture: false, runtime_update: false,
        runtime_provision: false, suspended_runtime: false, home_recovery: false, unpublished_recovery: false, archive_pending: false };
    let recovering = HoldSandbox { home_recovery: true, ..quiet };
    let archived = HoldSandbox { archive_pending: true, ..quiet };
    let paused = HoldSandbox { status: SandboxStatus::Paused, ..quiet };
    assert(parent_is_quiet(parent, &quiet) && !parent_is_quiet(parent, &recovering) && !parent_is_quiet(parent, &archived) && !parent_is_quiet(parent, &paused)); // checks quiet_parent_rule with hold_query_client::lifecycle_work_or_an_open_archive_ends_the_hold in ownership_hold::the_query_joins_only_the_exact_quiet_parent
}

}
