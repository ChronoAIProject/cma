verus! {

pub open spec fn turn_timeout_parent_rule(
    expected_owner: &str, parent_owner: &str, status: &str, allowed: bool,
) -> bool {
    allowed == (expected_owner@ == parent_owner@
        && !set!["retiring"@, "retired"@].contains(status@))
}

pub open spec fn turn_timeout_fence_rule(id: &str, revision: i64, fence: ParentFence<'_>) -> bool {
    fence.id@ == id@ && fence.revision == revision
        && fence.counter@ == "turn_policy_parent_fence"@ && fence.increment == 1
}

pub open spec fn turn_timeout_competing_rule(
    agent: &str, command: &str, filter: CompetingCommands<'_>,
) -> bool {
    filter.agent@ == agent@ && filter.command@ == command@
        && filter.statuses@[0]@ == "queued"@
        && filter.statuses@[1]@ == "in_progress"@
        && filter.statuses@[2]@ == "waiting_action"@
        && filter.kind_field@ == "record.receipt.envelope.command.type"@
        && filter.excluded_kind@ == "message"@
}

pub open spec fn turn_timeout_receipt_rule(
    action: &str, fingerprint: &str, agent: &str, sequence: i64, fields: ReceiptFields<'_>,
) -> bool {
    fields.version == 1 && fields.action@ == action@ && fields.fingerprint@ == fingerprint@
        && fields.agent@ == agent@ && fields.sequence == sequence
}

pub open spec fn turn_timeout_commit_rule<E>(resolution: CommitResolution<E>, action: CommitAction<E>) -> bool {
    match action {
        CommitAction::Published => resolution is Committed,
        CommitAction::CheckReceipt => resolution is Unknown,
        CommitAction::Conflict => resolution is Retry,
        CommitAction::Failed(retained) => resolution matches CommitResolution::Failed(error) && error == retained,
    }
}

pub open spec fn turn_timeout_confirmation_rule<E>(
    observed: Result<bool, E>, result: Result<(), ConfirmationFailure<E>>,
) -> bool {
    match observed {
        Ok(true) => result == Ok(()),
        Ok(false) => match result {
            Err(ConfirmationFailure::Unconfirmed(message)) =>
                message@ == "turn policy commit outcome unconfirmed"@,
            _ => false,
        },
        Err(error) => result == Err(ConfirmationFailure::Read(error)),
    }
}

pub open spec fn turn_timeout_command_open_rule(receipt: bool, history_seal: bool, allowed: bool) -> bool {
    !allowed == (receipt || history_seal)
}

pub open spec fn turn_timeout_receipt_write_rule(command: &str, revision: i64, plan: ReceiptWrite<'_>) -> bool {
    plan.command@ == command@ && plan.revision == revision
        && plan.receipt_field@ == "turn_policy_publication"@ && !plan.exists
}

#[verifier::prophetic]
pub open spec fn turn_timeout_command_current_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    stored: &'a T, expected: &'a T, equal: F, receipt: bool, history_seal: bool, result: bool,
) -> bool {
    exists |same: bool| #[trigger] equal.ensures((stored, expected), same)
        && result == (same && turn_timeout_command_open_rule(receipt, history_seal, true))
}

#[verifier::prophetic]
pub open spec fn turn_timeout_receipt_confirmed_rule<
    S: FnOnce() -> Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>,
>(receipt: bool, status: S, result: bool) -> bool {
    if receipt {
        exists |found: Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>|
            #[trigger] status.ensures((), found)
                && result == (found matches Some(value) && value is Failed)
    } else {
        !result
    }
}

// The comparison of the two records has one answer.
#[verifier::prophetic]
pub open spec fn single_record_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(equal: F, stored: &'a T, expected: &'a T) -> bool {
    !(equal.ensures((stored, expected), true) && equal.ensures((stored, expected), false))
}

// The status of the command is read with one result.
#[verifier::prophetic]
pub open spec fn single_status_answer<
    S: FnOnce() -> Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>,
>(status: S) -> bool {
    forall |a: Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>, b: Option<cma_conversation_types::sandbox::agent_io::AgentResponseStatus>| #[trigger] status.ensures((), a) && #[trigger] status.ensures((), b) ==> a == b
}

} // verus!
