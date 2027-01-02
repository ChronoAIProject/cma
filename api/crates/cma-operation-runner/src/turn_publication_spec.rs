verus! {

pub open spec fn queued_sequence_present(queue: &[u64], sequence: u64, found: bool) -> bool {
    found <==> exists|i: int| 0 <= i < queue.len() && #[trigger] queue[i] == sequence
}

pub open spec fn log_admits_input(logs: &[PublicationLog]) -> bool {
    exists|i: int| 0 <= i < logs.len() && (#[trigger] logs[i] is Input)
}

pub open spec fn operation_admits_input(previous: Option<u64>, next: Option<u64>) -> bool {
    next is Some && next != previous
}

pub open spec fn claimed_input_result(change: InputChange<'_>, input: bool) -> bool {
    input <==> (
        log_admits_input(change.logs)
        || operation_admits_input(change.old_operation, change.new_operation)
        || (exists|i: int| 0 <= i < change.new_queue.len()
            && !queued_sequence_present(change.old_queue, #[trigger] change.new_queue[i], true))
        || (change.new_first_message is Some && change.new_first_message != change.old_first_message)
    )
}

pub open spec fn claimed_timeout_result(
    blocks: bool, input: bool, policy_equal: bool, allowed: bool,
) -> bool {
    allowed <==> (blocks ==> !input && policy_equal)
}

pub open spec fn skill_publication_matches(observed: ClaimedAdmission<'_>) -> bool {
    (observed.parent_status matches Some(SandboxStatus::Active))
        && (observed.skill matches Some(skill) && observed.skill_log matches Some(log)
            && log.pending && skill@ == log.id@)
}

pub open spec fn claimed_admission_result(
    observed: ClaimedAdmission<'_>, step: ClaimedAdmissionStep,
) -> bool {
    let admission = observed.skill_admission || observed.title_changed || observed.input;
    let execution_fence = observed.execution || observed.trigger;
    let good = (observed.skill_admission ==> skill_publication_matches(observed))
        && (observed.work_changed ==> observed.skill_admission)
        && !observed.settings
        && !(observed.execution && observed.trigger)
        && (execution_fence ==> observed.guard && admission);
    (step is Conflict && (!good || (admission && !observed.guard)))
        || (step is Unguarded && good && !observed.guard && !admission)
        || (step matches ClaimedAdmissionStep::CheckParent(value)
            && good && observed.guard && value == admission)
}

pub open spec fn scope_matches(parent: PublicationScope<'_>, agent: PublicationScope<'_>) -> bool {
    parent.sandbox@ == agent.sandbox@ && parent.owner@ == agent.owner@
}

pub open spec fn claimed_parent_result(
    parent: Option<ClaimedParent<'_>>,
    current: PublicationScope<'_>,
    proposed: PublicationScope<'_>,
    admission: bool,
    step: ClaimedParentStep,
) -> bool {
    match parent {
        None => step is Conflict,
        Some(parent) => {
            let related = (admission || parent.queue_recovery)
                && scope_matches(parent.scope, current) && scope_matches(parent.scope, proposed);
            (step is CheckpointInProgress && related && parent.checkpoint_capture)
                || (step is CheckGuard && related && !parent.checkpoint_capture && parent.status is Active)
                || (step is Conflict && (!related || (!parent.checkpoint_capture && !(parent.status is Active))))
        }
    }
}

pub open spec fn terminal_for(log: PublicationLog, turn: u64) -> bool {
    log matches PublicationLog::TurnEnd(sequence) && turn == sequence
}

pub open spec fn ordinary_timeout_result(
    equal: bool,
    turn: Option<u64>,
    active: Option<u64>,
    proposed_active: Option<u64>,
    logs: &[PublicationLog],
    step: OrdinaryTimeoutStep,
) -> bool {
    let external = exists|i: int| 0 <= i < logs.len() && (#[trigger] logs[i] is ExternalApproval);
    let close = (turn matches Some(sequence) && active == turn && proposed_active is None
        && (exists|i: int| 0 <= i < logs.len() && terminal_for(#[trigger] logs[i], sequence)));
    (step is Accept && equal && !external)
        || (step is Supersede && !equal && close)
        || (step is Conflict && ((equal && external) || (!equal && !close)))
}

pub open spec fn timeout_is_replay(
    timeout: Option<RetainedTimeout<'_>>, action: &str, failed: bool,
) -> bool {
    failed && (timeout matches Some(timeout) && timeout.blocks_dispatch && timeout.action@ == action@)
}

#[verifier::prophetic]
pub open spec fn timeout_command_one_answer<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    timeout: Option<RetainedTimeout<'_>>,
    action: &str,
    failed: bool,
    recorded: &'a T,
    expected: &'a T,
    equal: Eq,
) -> bool {
    !timeout_is_replay(timeout, action, failed) ==> {
        equal.requires((recorded, expected))
            && equal.ensures((recorded, expected), true) != equal.ensures((recorded, expected), false)
    }
}

#[verifier::prophetic]
pub open spec fn timeout_settlement_result<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    timeout: Option<RetainedTimeout<'_>>,
    action: &str,
    failed: bool,
    recorded: &'a T,
    expected: &'a T,
    equal: Eq,
    step: TimeoutSettlementStep,
) -> bool {
    let replay = timeout_is_replay(timeout, action, failed);
    (step is Replay && replay)
        || (step is ReadLane && !replay && equal.ensures((recorded, expected), true))
        || (step is Conflict && !replay && equal.ensures((recorded, expected), false))
}

pub open spec fn same_conversation(left: Option<&str>, right: Option<&str>) -> bool {
    (left is None && right is None)
        || (left matches Some(a) && right matches Some(b) && a@ == b@)
}

pub open spec fn publication_agent_live(status: AgentStatus) -> bool {
    status is Starting || status is Ready || status is Working || status is WaitingApproval
        || status is Paused
}

pub open spec fn exact_publication_position(position: ClaimedPosition<'_>, count: u64) -> bool {
    position.timestamp is Some
        && position.generation != 0 && count != 0
        && publication_agent_live(position.current.status)
        && publication_agent_live(position.next.status)
        && position.current.revision == position.expected_revision
        && position.next.revision as int == position.expected_revision as int + 1
        && position.current.sequence == position.expected_sequence
        && position.next.sequence as int == position.expected_sequence as int + count as int
        && same_conversation(position.current.conversation, position.next.conversation)
        && position.current.generation == Some(position.generation)
        && position.next.generation == Some(position.generation)
}

pub open spec fn claimed_position_result(
    position: ClaimedPosition<'_>, step: ClaimedPositionStep,
) -> bool {
    let tail_exact = position.log_tail == position.current.sequence;
    if !tail_exact || position.count is None {
        step is SequenceConflict
    } else if position.expected_revision == u64::MAX {
        step is Conflict
    } else {
        let count = position.count.unwrap();
        if position.expected_sequence as int + count as int > u64::MAX as int {
            step is SequenceConflict
        } else {
            (step is CheckAgent && exact_publication_position(position, count))
                || (step is Conflict && !exact_publication_position(position, count))
        }
    }
}

#[verifier::prophetic]
pub open spec fn publication_record_one_answer<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>, proposed: Option<&'a T>, equal: Eq,
) -> bool {
    (expected is Some && proposed is Some) ==> {
        let a = expected.unwrap();
        let b = proposed.unwrap();
        equal.requires((a, b))
            && equal.ensures((a, b), true) != equal.ensures((a, b), false)
    }
}

#[verifier::prophetic]
pub open spec fn publication_record_matches_result<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: Option<&'a T>, proposed: Option<&'a T>, equal: Eq, matches: bool,
) -> bool {
    matches <==> (expected matches Some(a) && proposed matches Some(b)
        && equal.ensures((a, b), true))
}

#[verifier::prophetic]
pub open spec fn approval_answers<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: &'a [&'a T], recorded: &'a [&'a T], equal: Eq,
) -> bool {
    forall|i: int| 0 <= i < expected.len() && expected.len() == recorded.len() ==> {
        equal.requires((#[trigger] expected[i], #[trigger] recorded[i]))
            && equal.ensures((expected[i], recorded[i]), true)
                != equal.ensures((expected[i], recorded[i]), false)
    }
}

#[verifier::prophetic]
pub open spec fn approval_prefix<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: &'a [&'a T], recorded: &'a [&'a T], equal: Eq, end: int,
) -> bool {
    forall|i: int| 0 <= i < end ==>
        equal.ensures((#[trigger] expected[i], #[trigger] recorded[i]), true)
}

#[verifier::prophetic]
pub open spec fn approval_publication_result<'a, T, Eq: Fn(&'a T, &'a T) -> bool>(
    expected: &'a [&'a T], recorded: &'a [&'a T], equal: Eq, matches: bool,
) -> bool {
    matches <==> (expected.len() == recorded.len()
        && approval_prefix(expected, recorded, equal, expected.len() as int))
}

pub open spec fn claimed_queue_head_result(queue: &[Option<u64>], sequence: Option<u64>) -> bool {
    ||| sequence is None && (forall|i: int| 0 <= i < queue.len() ==> (#[trigger] queue[i] is None))
    ||| (exists|i: int| 0 <= i < queue.len() && sequence is Some
        && #[trigger] queue[i] == sequence
        && (forall|j: int| 0 <= j < i ==> (#[trigger] queue[j] is None)))
}

#[verifier::prophetic]
pub open spec fn claimed_queue_answers<'a, A, L, AgentEq, LogEq>(
    expected: &'a A,
    proposed: &'a A,
    log: &'a L,
    observed: &'a [L],
    same_agent: AgentEq,
    same_log: LogEq,
) -> bool
where
    AgentEq: Fn(&'a A, &'a A) -> bool,
    LogEq: Fn(&'a L, &'a L) -> bool,
{
    same_agent.requires((expected, proposed))
        && same_agent.ensures((expected, proposed), true)
            != same_agent.ensures((expected, proposed), false)
        && ((observed.len() == 1 && same_agent.ensures((expected, proposed), true)) ==> {
            same_log.requires((log, &observed[0]))
                && same_log.ensures((log, &observed[0]), true)
                    != same_log.ensures((log, &observed[0]), false)
        })
}

#[verifier::prophetic]
pub open spec fn claimed_queue_postimage_result<'a, A, L, AgentEq, LogEq>(
    expected: &'a A,
    proposed: &'a A,
    log: &'a L,
    observed: &'a [L],
    same_agent: AgentEq,
    same_log: LogEq,
    matched: bool,
) -> bool
where
    AgentEq: Fn(&'a A, &'a A) -> bool,
    LogEq: Fn(&'a L, &'a L) -> bool,
{
    matched <==> (observed.len() == 1
        && same_agent.ensures((expected, proposed), true)
        && same_log.ensures((log, &observed[0]), true))
}

pub open spec fn guarded_context_refresh(guard: bool, operation: Option<ContextOperation>) -> bool {
    guard && (operation matches Some(op) && op.refresh && op.dispatch_fenced)
}

pub open spec fn blocks_context(command: ContextCommand<'_>, agent: &str) -> bool {
    command.agent@ == agent@ && !command.terminal
}

pub open spec fn context_has_blocker(rows: &[ContextCommand<'_>], agent: &str) -> bool {
    exists|i: int| 0 <= i < rows.len() && blocks_context(#[trigger] rows[i], agent)
}

pub open spec fn claimed_context_result(
    guard: bool,
    operation: Option<ContextOperation>,
    agent: &str,
    commands: Option<&[ContextCommand<'_>]>,
    step: ClaimedContextStep,
) -> bool {
    let guarded = guarded_context_refresh(guard, operation);
    let blocked = commands matches Some(rows) && context_has_blocker(rows, agent);
    (step is Bind && (!guarded || (commands is Some && !blocked)))
        || (step is ReadCommands && guarded && commands is None)
        || (step is Conflict && guarded && blocked)
}

}
