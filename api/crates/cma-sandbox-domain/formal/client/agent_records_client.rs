use cma_runtime_wire::agent::{PermissionLevel as RuntimePermission, ReasoningEffort as RuntimeEffort};
use cma_sandbox_domain::agent::lifecycle::agent_is_idle;
use cma_sandbox_domain::agent_log_records::*;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::agent_preference_record::*;
use cma_sandbox_domain::agent_setting_record::runtime_choices;
use cma_sandbox_domain::capabilities::*;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::typed_failure::TypedFailure;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_preparation_action() {
    let add = AgentPreparationStage::AddWorktree.action();
    let skill = AgentPreparationStage::InstallSkill.action();
    let ready = AgentPreparationStage::PublishReady.action();
    let ghost exact = add@ == "adding the Worktree"@ && skill@ == "installing an Agent skill"@ && ready@ == "publishing Agent readiness"@;
    assert(exact); // checks preparation_action_rule with agent_records_client::check_preparation_action in agent_records::each_preparation_stage_keeps_its_words
}

pub fn check_initial_preparation(first: TypedFailure, second: TypedFailure) {
    let ghost (current, earlier) = (first, second);
    let failed: AgentLogKind<u8> = AgentLogKind::InitialPreparationFailed { stage: AgentPreparationStage::AddWorktree, failure: first };
    let retained: AgentLogKind<u8> = AgentLogKind::Historical { payload: 0, preparation_failure: Some((AgentPreparationStage::PublishReady, second)) };
    let other: AgentLogKind<u8> = AgentLogKind::Deleted;
    let now = failed.initial_preparation_failure();
    let before = retained.initial_preparation_failure();
    let none = other.initial_preparation_failure();
    let ghost exact = now == Some((AgentPreparationStage::AddWorktree, &current)) && before == Some((AgentPreparationStage::PublishReady, &earlier)) && none is None;
    assert(exact); // checks initial_preparation_rule with agent_records_client::check_initial_preparation in agent_records::only_a_failed_preparation_names_its_stage
}

pub fn check_capacity_failure(first: TypedFailure, second: TypedFailure, unknown: &str)
    requires unknown@ != "publish_connection"@, unknown@ != "dispatch_first_message"@,
{
    let ghost (current, earlier) = (first, second);
    let capacity: AgentLogKind<u8> = AgentLogKind::LifecycleCapacityExhausted { failure: first };
    let retained: AgentLogKind<u8> = AgentLogKind::Historical { payload: 0, preparation_failure: Some((AgentPreparationStage::PublishReady, second)) };
    let other: AgentLogKind<u8> = AgentLogKind::Deleted;
    let own = capacity.capacity_failure(None, None);
    let step = retained.capacity_failure(Some("work_step_failed"), Some("dispatch_first_message"));
    let kept = retained.capacity_failure(Some("work_step_failed"), Some(unknown));
    let none = other.capacity_failure(Some("work_step_failed"), Some("publish_connection"));
    let ghost exact = own == CapacityFailure::Recorded(&current) && step is RetainedStep && kept == CapacityFailure::Recorded(&earlier) && none is Absent;
    assert(exact); // checks capacity_failure_rule with agent_records_client::check_capacity_failure in agent_records::a_capacity_recovery_starts_from_the_same_failure
}

pub open spec fn starts_turn(entry: &AgentLogEntry<AgentLogKind<u8>>, turn: u64, origin: &str) -> bool {
    match entry.kind {
        AgentLogKind::TurnStarted { turn_sequence, origin_key: Some(key), .. } => turn_sequence == turn && key@ == origin@,
        _ => false,
    }
}

pub fn check_command_origin(
    own: &AgentLogEntry<AgentLogKind<u8>>, moved: &AgentLogEntry<AgentLogKind<u8>>, foreign: &AgentLogEntry<AgentLogKind<u8>>,
    ended: &AgentLogEntry<AgentLogKind<u8>>, command: &str, trigger: &str,
)
    requires
        "command:".spec_bytes().is_prefix_of(vstd::utf8::encode_utf8(command@)),
        !"command:".spec_bytes().is_prefix_of(vstd::utf8::encode_utf8(trigger@)),
        starts_turn(own, own.seq, command), moved.seq == 5, starts_turn(moved, 4, command),
        starts_turn(foreign, foreign.seq, trigger), ended.kind is Deleted,
{
    let named = own.command_origin();
    let later = moved.command_origin();
    let other = foreign.command_origin();
    let none = ended.command_origin();
    let ghost exact = named is Some && named->0@ == command@ && later is None && other is None && none is None;
    assert(exact); // checks command_origin_rule with agent_records_client::check_command_origin in agent_records::only_the_first_row_of_a_turn_names_its_command
}

pub fn check_empty_preferences() {
    let empty = AgentPreferences { title: None, revision: 0 }.is_empty();
    let saved = AgentPreferences { title: None, revision: 1 }.is_empty();
    assert(empty && !saved); // checks empty_preferences_rule with agent_records_client::check_empty_preferences in agent_records::preferences_are_empty_before_their_first_revision
}

pub fn check_preferences(kept: &AgentPreferences, broken: &AgentPreferences)
    requires
        kept.title is Some, valid_title_rule(kept.title->0@, true),
        broken.title is Some, !valid_title_rule(broken.title->0@, true),
{
    let valid = kept.validate();
    let refused = broken.validate();
    assert(valid is Ok && refused is Err); // checks preferences_validation_rule with agent_records_client::check_preferences in agent_records::stored_preferences_need_a_valid_title
}

pub fn check_runtime_choices() {
    let first = runtime_choices(ThinkingEffort::XHigh, PermissionLevel::Guarded);
    let second = runtime_choices(ThinkingEffort::Minimal, PermissionLevel::Autonomous);
    let ghost exact = first == (RuntimeEffort::XHigh, RuntimePermission::Guarded) && second == (RuntimeEffort::Minimal, RuntimePermission::Autonomous);
    assert(exact); // checks runtime_choices_rule with agent_records_client::check_runtime_choices in agent_records::the_runtime_gets_the_saved_choices
}

pub fn check_idle(delivered: &[QueuedAgentMessage], waiting: &[QueuedAgentMessage])
    requires
        delivered@.len() == 1, delivered@[0].state is Delivered,
        waiting@.len() == 1, waiting@[0].state is Queued,
{
    let idle = agent_is_idle(AgentStatus::Ready, true, None, None, delivered, Some(FirstMessageDelivery::Completed), Some(AgentOperationDelivery::WriteConfirmed));
    let queued = agent_is_idle(AgentStatus::Ready, true, None, None, waiting, None, None);
    let turning = agent_is_idle(AgentStatus::Ready, true, None, Some(1), delivered, None, None);
    let held = agent_is_idle(AgentStatus::Ready, true, None, None, delivered, None, Some(AgentOperationDelivery::DispatchFenced));
    proof { assert(!(waiting@[0].state is Delivered)); }
    assert(idle && !queued && !turning && !held); // checks idle_agent_rule with agent_records_client::check_idle in agent_records::an_idle_agent_has_nothing_open
}

pub fn check_offered(offered: &[RuntimeCapability])
    requires offered@ == seq![RuntimeCapability::Conversation, RuntimeCapability::Usage],
{
    let usage = is_offered(offered, RuntimeCapability::Usage);
    let steer = is_offered(offered, RuntimeCapability::Steer);
    proof { assert(offered@[1] == RuntimeCapability::Usage); }
    assert(usage && !steer); // checks offered_ability_rule with agent_records_client::check_offered in agent_records::a_request_names_its_first_missing_ability
}

pub fn check_missing(offered: &[RuntimeCapability], required: &[RuntimeCapability], fitting: &[RuntimeCapability])
    requires
        offered@ == seq![RuntimeCapability::Conversation, RuntimeCapability::Usage],
        required@ == seq![RuntimeCapability::Usage, RuntimeCapability::Steer, RuntimeCapability::Snapshot],
        fitting@ == seq![RuntimeCapability::Usage],
{
    let missing = first_missing(offered, required);
    let none = first_missing(offered, fitting);
    proof {
        assert(offered@[1] == RuntimeCapability::Usage && offered@.contains(required@[0]) && offered@.contains(fitting@[0]));
        assert(!offered@.contains(required@[1]));
    }
    let ghost exact = missing == Some(RuntimeCapability::Steer) && none is None;
    assert(exact); // checks missing_ability_rule with agent_records_client::check_missing in agent_records::a_request_names_its_first_missing_ability
}

} // verus!
