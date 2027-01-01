use cma_sandbox_domain::agent::admission::*;
use cma_sandbox_domain::agent_transition::AgentRuntimeEffects;
use cma_sandbox_domain::provenance_records::AgentOrigin;
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_lineage(name: &str, other: &str)
    requires name@ != other@,
{
    let own = RecordLineage { worktree: name, workspace: name, sandbox: name, owner: name };
    let same = matching_lineage(own, own);
    let worktree = matching_lineage(own, RecordLineage { worktree: other, ..own });
    let workspace = matching_lineage(own, RecordLineage { workspace: other, ..own });
    let sandbox = matching_lineage(own, RecordLineage { sandbox: other, ..own });
    let owner = matching_lineage(own, RecordLineage { owner: other, ..own });
    assert(same is Ok && worktree is Err && workspace is Err && sandbox is Err && owner is Err); // checks agent_lineage_rule with agent_admission_client::check_lineage in agent_record::an_agent_and_its_worktree_name_the_same_lineage
}

pub fn check_prerequisites(agent: &str, other: &str)
    requires agent@ != other@,
{
    let ready = WorktreeAssignment { status: WorktreeStatus::Ready, agent: Some(agent), base_commit: agent };
    let started = startup_prerequisites(ready, agent, 1, 1);
    let failed = startup_prerequisites(WorktreeAssignment { status: WorktreeStatus::Failed, ..ready }, other, 0, 0);
    let foreign = startup_prerequisites(ready, other, 0, 0);
    let free = startup_prerequisites(WorktreeAssignment { agent: None, ..ready }, agent, 1, 1);
    let unrevised = startup_prerequisites(ready, agent, 0, 1);
    let unfenced = startup_prerequisites(ready, agent, 1, 0);
    let ghost unready = Err::<(), SandboxModelError>(SandboxModelError::Prerequisite { resource: "agent", detail: "worktree is not ready" });
    let ghost taken = Err::<(), SandboxModelError>(SandboxModelError::Prerequisite { resource: "agent", detail: "worktree is already assigned" });
    assert(started is Ok && failed == unready && foreign == taken && free == taken && unrevised is Err && unfenced is Err); // checks agent_prerequisites_rule with agent_admission_client::check_prerequisites in agent_record::a_start_needs_a_ready_worktree_of_its_own
}

pub fn check_new_agent(
    worktree: WorktreeAssignment<'_>, agent: NewAgent<'_>, effects: AgentRuntimeEffects, earlier: EarlierRecords,
) {
    let origin = AgentOrigin::Manual;
    let revised = new_agent_admitted(worktree, NewAgent { revision: 2, ..agent }, &origin, effects, earlier);
    let failed = new_agent_admitted(worktree, agent, &origin, effects, EarlierRecords { failure: true, ..earlier });
    let opened = new_agent_admitted(worktree, agent, &origin, AgentRuntimeEffects { conversation_id: true, ..effects }, earlier);
    assert(revised is Err && failed is Err && opened is Err); // checks new_agent_rule with agent_admission_client::check_new_agent in agent_record::a_new_agent_starts_without_a_past
}

pub fn check_retained_timeout(open: bool) {
    let own = TimeoutCheck { valid: true, same_incarnation: true, open };
    let kept = retained_timeout(Some(own));
    let none = retained_timeout(None);
    let invalid = retained_timeout(Some(TimeoutCheck { valid: false, ..own }));
    let foreign = retained_timeout(Some(TimeoutCheck { same_incarnation: false, ..own }));
    assert(kept is Ok && none is Ok && invalid is Err && foreign is Err); // checks retained_timeout_rule with agent_admission_client::check_retained_timeout in agent_record::a_stored_timeout_belongs_to_its_agent
}

pub fn check_purge_block() {
    let ended = TimeoutCheck { valid: true, same_incarnation: true, open: false };
    let clear = timeout_blocks_purge(Some(ended));
    let none = timeout_blocks_purge(None);
    let open = timeout_blocks_purge(Some(TimeoutCheck { open: true, ..ended }));
    let invalid = timeout_blocks_purge(Some(TimeoutCheck { valid: false, ..ended }));
    let foreign = timeout_blocks_purge(Some(TimeoutCheck { same_incarnation: false, ..ended }));
    assert(!clear && !none && open && invalid && foreign); // checks purge_block_rule with agent_admission_client::check_purge_block in agent_record::only_an_ended_timeout_of_this_agent_allows_the_purge
}

pub fn check_queue(rising: &[QueuedAgentMessage], level: &[QueuedAgentMessage], long: &[QueuedAgentMessage])
    requires
        rising@.len() == 2, rising@[0].sequence < rising@[1].sequence,
        level@.len() == 2, level@[0].sequence == level@[1].sequence,
        long@.len() == 65,
{
    let ordered = queue_in_order(rising);
    let repeated = queue_in_order(level);
    let full = queue_in_order(long);
    assert(level@[1 - 1].sequence == level@[1].sequence);
    assert(ordered && !repeated && !full); // checks queue_order_rule with agent_admission_client::check_queue in agent_record::the_queue_rises_and_holds_at_most_64_messages
}

pub fn check_stored_conversation(queue: &[QueuedAgentMessage], last: u64)
    requires queue@.len() == 0, last < u64::MAX,
{
    let conversation = RetainedConversation {
        status: AgentStatus::Starting, previously_ready: false, conversation_id: None,
        runtime_generation: None, active_turn: None, last_seq: last,
    };
    let parts = StoredParts {
        settings: None, preferences: true, queued_messages: true, first_message: None,
        operation: Some(true), operation_sequence: Some(last),
    };
    let kept = stored_conversation(conversation, parts, queue);
    let newer = stored_conversation(conversation, StoredParts { operation_sequence: Some(last + 1), ..parts }, queue);
    let settings = stored_conversation(conversation, StoredParts { settings: Some(false), ..parts }, queue);
    let unopened = stored_conversation(RetainedConversation { status: AgentStatus::Ready, ..conversation }, parts, queue);
    assert(kept is Ok && newer is Err && settings is Err && unopened is Err); // checks stored_conversation_rule with agent_admission_client::check_stored_conversation in agent_record::a_stored_conversation_needs_each_valid_part
}

} // verus!
