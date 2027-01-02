use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn agent_worktree_lineage_result(
    agent: AgentWorktreeLineage<'_>, worktree: AgentWorktreeLineage<'_>, result: bool,
) -> bool {
    result <==> (agent.worktree@, agent.workspace@, agent.sandbox@, agent.owner@)
        == (worktree.worktree@, worktree.workspace@, worktree.sandbox@, worktree.owner@)
}

pub open spec fn agent_prerequisite_result(
    status: WorktreeStatus, assigned: Option<&str>, agent: &str,
    revision: u64, next_fence: u64, action: AgentPrerequisite,
) -> bool {
    let ready = status is Ready;
    let owns = assigned matches Some(candidate) && candidate@ == agent@;
    let numbered = revision > 0 && next_fence > 0;
    match action {
        AgentPrerequisite::WorktreeNotReady => !ready,
        AgentPrerequisite::WorktreeNotAssigned => ready && !owns,
        AgentPrerequisite::Revision => ready && owns && !numbered,
        AgentPrerequisite::ReadConversation => ready && owns && numbered,
    }
}

pub open spec fn agent_conversation_identity_result(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>,
    generation: Option<u64>, valid: bool,
) -> bool {
    let mandatory = status is Ready || status is Working || status is WaitingApproval
        || status is Paused || ((status is Stopped || status is Deleted) && ready_at is Some);
    let present = conversation matches Some(id) && generation matches Some(number)
        && id.spec_bytes().len() <= 512 && number > 0
        && (exists |index: int| 0 <= index < id@.len() && !(#[trigger] id@[index]).is_whitespace());
    valid <==> present || (!mandatory && conversation is None && generation is None)
}


pub open spec fn agent_active_turn_result(status: AgentStatus, turn: Option<u64>, valid: bool) -> bool {
    valid <==> turn is None || (turn matches Some(sequence) && sequence > 0 && !(status is Ready))
}

pub open spec fn agent_operation_position_result(sequence: u64, last_seq: u64, valid: bool) -> bool {
    valid <==> sequence <= last_seq
}

#[verifier::prophetic]
pub open spec fn queue_ordered_through<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], observe: F, index: int, sequence: u64,
) -> bool {
    &&& observe.ensures((&messages@[index],), Some(sequence))
    &&& (index > 0 ==> exists |earlier: u64| earlier < sequence
        && #[trigger] observe.ensures((&messages@[index - 1],), Some(earlier)))
}

#[verifier::prophetic]
pub open spec fn agent_queue_row<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], observe: F, index: int,
) -> bool {
    exists |sequence: u64| #[trigger] queue_ordered_through(messages, observe, index, sequence)
}

#[verifier::prophetic]
pub open spec fn agent_queue_prefix<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], observe: F, end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> #[trigger] agent_queue_row(messages, observe, index)
}

#[verifier::prophetic]
pub open spec fn agent_queue_observation_has_one_answer<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], observe: F, index: int,
) -> bool {
    forall |first: Option<u64>, second: Option<u64>|
        #[trigger] observe.ensures((&messages@[index],), first)
            && #[trigger] observe.ensures((&messages@[index],), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn agent_queue_answers<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], limit: usize, observe: F,
) -> bool {
    messages.len() <= limit ==> forall |index: int| 0 <= index < messages.len()
        && agent_queue_prefix(messages, observe, index) ==> {
        &&& #[trigger] observe.requires((&messages@[index],))
        &&& agent_queue_observation_has_one_answer(messages, observe, index)
    }
}

#[verifier::prophetic]
pub open spec fn agent_queue_result<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], limit: usize, observe: F, accepted: bool,
) -> bool {
    accepted <==> messages.len() <= limit && agent_queue_prefix(messages, observe, messages.len() as int)
}


#[verifier::prophetic]
pub open spec fn agent_bootstrap_observation_ready<F: FnOnce() -> bool>(base: &str, read: F) -> bool {
    base.spec_bytes().len() == 0 ==> read.requires(())
        && !(read.ensures((), true) && read.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn agent_bootstrap_result<F: FnOnce() -> bool>(base: &str, read: F, accepted: bool) -> bool {
    accepted <==> base.spec_bytes().len() != 0 || read.ensures((), true)
}

pub open spec fn agent_admission_header_result(
    worktree: WorktreeStatus, assignee: Option<&str>, agent: AgentAdmissionHeader<'_>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& worktree is Creating
        &&& (assignee matches Some(id) && id@ == agent.id@)
        &&& agent.status is Starting
        &&& agent.revision == 1
        &&& agent.key.spec_bytes().len() <= 256
        &&& (exists |index: int| 0 <= index < agent.key@.len()
            && !(#[trigger] agent.key@[index]).is_whitespace())
        &&& cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(agent.fingerprint.spec_bytes())
        &&& agent.conversation_supported
        &&& !agent.failure_present
        &&& agent.conversation is None && agent.generation is None
        &&& agent.last_seq == 1 && agent.active_turn is None
        &&& !agent.timeout_present && !agent.settings_present
    }
}

pub open spec fn agent_admission_tail_result(tail: AgentAdmissionTail, accepted: bool) -> bool {
    accepted <==> (tail.guidance_revision, tail.queue_len, tail.recovery_len) == (0u64, 0usize, 0usize)
        && tail.observations_empty
        && !tail.operation_present
        && tail.next_fence > 0
        && !tail.skills_resolved
}


pub open spec fn conversation_shape_agrees(shape: AgentConversationShape) -> bool {
    shape.identity_valid && agent_active_turn_result(shape.status, shape.turn, true)
        && shape.queue_valid
}

#[verifier::prophetic]
pub open spec fn agent_conversation_read_has_one_answer<F: Fn(AgentConversationRead) -> bool>(
    read: F, slot: AgentConversationRead,
) -> bool {
    !(read.ensures((slot,), true) && read.ensures((slot,), false))
}

#[verifier::prophetic]
pub open spec fn agent_conversation_slot_ready<F: Fn(AgentConversationRead) -> bool>(
    read: F, slot: AgentConversationRead,
) -> bool {
    read.requires((slot,)) && agent_conversation_read_has_one_answer(read, slot)
}

#[verifier::prophetic]
pub open spec fn agent_conversation_reads_ready<F: Fn(AgentConversationRead) -> bool>(
    shape: AgentConversationShape, read: F,
) -> bool {
    let settings = read.ensures((AgentConversationRead::Settings,), true);
    let preferences = read.ensures((AgentConversationRead::Preferences,), true);
    let first = read.ensures((AgentConversationRead::FirstMessage,), true);
    &&& agent_conversation_slot_ready(read, AgentConversationRead::Settings)
    &&& (settings ==> agent_conversation_slot_ready(read, AgentConversationRead::Preferences))
    &&& (settings && preferences && conversation_shape_agrees(shape)
        ==> agent_conversation_slot_ready(read, AgentConversationRead::FirstMessage))
    &&& (settings && preferences && conversation_shape_agrees(shape) && first
        ==> agent_conversation_slot_ready(read, AgentConversationRead::Operation))
}

#[verifier::prophetic]
pub open spec fn agent_conversation_checks_result<F: Fn(AgentConversationRead) -> bool>(
    shape: AgentConversationShape, read: F, valid: bool,
) -> bool {
    valid <==> read.ensures((AgentConversationRead::Settings,), true)
        && read.ensures((AgentConversationRead::Preferences,), true)
        && conversation_shape_agrees(shape)
        && read.ensures((AgentConversationRead::FirstMessage,), true)
        && read.ensures((AgentConversationRead::Operation,), true)
}

}
