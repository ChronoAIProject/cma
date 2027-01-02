use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_agent_format_one_answer, forward_revive_agent_writer, forward_revive_command,
    forward_revive_owner_closure, ForwardReviveAgentWriter, ForwardReviveCommand,
    ForwardReviveOwnerClosure,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn forward_failure_keeps_the_supplied_code_and_time<Code: Copy, Error: Copy>(
    at: &str,
    moved: &str,
    unavailable: Code,
    other_code: Code,
    conflict: Error,
)
    requires
        at@ != moved@,
        unavailable != other_code,
{
    let ready = forward_revive_command(AgentStatus::Ready, at, unavailable, conflict);
    let failed = forward_revive_command(AgentStatus::Failed, at, unavailable, conflict);
    let shifted = forward_revive_command(AgentStatus::Failed, moved, unavailable, conflict);
    let recoded = forward_revive_command(AgentStatus::Failed, at, other_code, conflict);
    let paused = forward_revive_command(AgentStatus::Paused, at, unavailable, conflict);
    let ghost exact = ready == ForwardReviveCommand::Runnable
        && failed == (ForwardReviveCommand::Failed { code: unavailable, at })
        && shifted == (ForwardReviveCommand::Failed { code: unavailable, at: moved })
        && recoded == (ForwardReviveCommand::Failed { code: other_code, at })
        && paused == ForwardReviveCommand::Refused(conflict);
    assert(exact); // checks forward_revive_command_result with revive_forward_companions_client::forward_failure_keeps_the_supplied_code_and_time in boundary::revive_forward_companions::forward_command_settlement_preserves_status_and_failure
}

proof fn disclose_qualified_format_answer<
    Format,
    Error,
    Read: FnOnce() -> Result<Option<Format>, Error>,
>(
    status: AgentStatus,
    attachment_present: bool,
    read_format: Read,
    answer: Result<Option<Format>, Error>,
)
    requires
        (status is Ready) == attachment_present,
        read_format.requires(()),
        read_format.ensures((), answer),
        forall|other: Result<Option<Format>, Error>|
            #[trigger] read_format.ensures((), other) ==> other == answer,
    ensures
        forward_revive_agent_format_one_answer(status, attachment_present, read_format),
{
    assert(read_format.ensures((), answer));
    assert forall|left: Result<Option<Format>, Error>, right: Result<Option<Format>, Error>|
        #[trigger] read_format.ensures((), left) && #[trigger] read_format.ensures((), right)
        implies left == right
    by {
        assert(left == answer);
        assert(right == answer);
    }
}

proof fn unqualified_format_needs_no_observation<
    Format,
    Error,
    Read: FnOnce() -> Result<Option<Format>, Error>,
>(
    status: AgentStatus,
    attachment_present: bool,
    read_format: Read,
)
    requires
        (status is Ready) != attachment_present,
    ensures
        forward_revive_agent_format_one_answer(status, attachment_present, read_format),
{
}

pub fn forward_agent_writer_reads_only_an_eligible_attachment() {
    let segmented = || -> (read: Result<Option<u8>, u16>)
        ensures read == Ok(Some(4u8))
    { Ok(Some(4)) };
    proof {
        assert(segmented.requires(()));
        assert(segmented.ensures((), Ok(Some(4u8))));
        assert forall|other: Result<Option<u8>, u16>|
            #[trigger] segmented.ensures((), other) implies other == Ok(Some(4u8)) by {}
        disclose_qualified_format_answer(
            AgentStatus::Ready,
            true,
            segmented,
            Ok(Some(4u8)),
        );
    }
    let attached = forward_revive_agent_writer(AgentStatus::Ready, true, segmented, 9u16);

    let legacy = || -> (read: Result<Option<u8>, u16>)
        ensures read == Ok(None)
    { Ok(None) };
    proof {
        assert(legacy.requires(()));
        assert(legacy.ensures((), Ok(None)));
        assert forall|other: Result<Option<u8>, u16>|
            #[trigger] legacy.ensures((), other) implies other == Ok(None) by {}
        disclose_qualified_format_answer(AgentStatus::Ready, true, legacy, Ok(None));
    }
    let plain = forward_revive_agent_writer(AgentStatus::Ready, true, legacy, 9u16);

    let broken = || -> (read: Result<Option<u8>, u16>)
        ensures read == Err(5u16)
    { Err(5) };
    proof {
        assert(broken.requires(()));
        assert(broken.ensures((), Err(5u16)));
        assert forall|other: Result<Option<u8>, u16>|
            #[trigger] broken.ensures((), other) implies other == Err(5u16) by {}
        disclose_qualified_format_answer(AgentStatus::Ready, true, broken, Err(5u16));
    }
    let unreadable = forward_revive_agent_writer(AgentStatus::Ready, true, broken, 9u16);

    let failed_row = || -> (read: Result<Option<u8>, u16>)
        ensures read == Ok(Some(4u8))
    { Ok(Some(4)) };
    proof {
        assert(failed_row.requires(()));
        assert(failed_row.ensures((), Ok(Some(4u8))));
        assert forall|other: Result<Option<u8>, u16>|
            #[trigger] failed_row.ensures((), other) implies other == Ok(Some(4u8)) by {}
        disclose_qualified_format_answer(
            AgentStatus::Failed,
            false,
            failed_row,
            Ok(Some(4u8)),
        );
    }
    let quiet = forward_revive_agent_writer(AgentStatus::Failed, false, failed_row, 9u16);

    let blocked = || -> (read: Result<Option<u8>, u16>)
        requires false
    { Ok(Some(4)) };
    proof {
        assert((AgentStatus::Ready is Ready) != false);
        unqualified_format_needs_no_observation(AgentStatus::Ready, false, blocked);
    }
    let missing = forward_revive_agent_writer(AgentStatus::Ready, false, blocked, 9u16);

    let foreign = || -> (read: Result<Option<u8>, u16>)
        requires false
    { Ok(None) };
    proof {
        assert((AgentStatus::Failed is Ready) != true);
        unqualified_format_needs_no_observation(AgentStatus::Failed, true, foreign);
    }
    let unexpected = forward_revive_agent_writer(AgentStatus::Failed, true, foreign, 9u16);

    let ghost exact = attached == Ok(ForwardReviveAgentWriter::Segmented)
        && plain == Ok(ForwardReviveAgentWriter::Legacy)
        && unreadable == Err(5u16)
        && quiet == Ok(ForwardReviveAgentWriter::Segmented)
        && missing == Err(9u16)
        && unexpected == Err(9u16);
    assert(exact); // checks forward_revive_agent_writer_result with revive_forward_companions_client::forward_agent_writer_reads_only_an_eligible_attachment in boundary::revive_forward_companions::forward_agent_writer_keeps_attachment_and_format_order
}

pub fn forward_owner_closure_returns_the_confirmation_or_complete_evidence() {
    let applied = forward_revive_owner_closure(
        Confirmed::Applied(()), Some(1u8), Some(2u8), Some(3u8),
    );
    let missing = forward_revive_owner_closure(
        Confirmed::Applied(()), Some(1u8), None::<u8>, Some(3u8),
    );
    let replayed = forward_revive_owner_closure(
        Confirmed::Replayed(()), Some(1u8), Some(2u8), Some(3u8),
    );
    let stale = forward_revive_owner_closure(
        Confirmed::StaleFence, Some(1u8), Some(2u8), Some(3u8),
    );
    let ghost exact = applied == (ForwardReviveOwnerClosure::WithClosure {
        slots: 1u8, predecessor: 2u8, pause_proof: 3u8,
    }) && missing == ForwardReviveOwnerClosure::WithoutClosure
        && replayed == ForwardReviveOwnerClosure::Return(Confirmed::Replayed(()))
        && stale == ForwardReviveOwnerClosure::Return(Confirmed::StaleFence);
    assert(exact); // checks forward_revive_owner_closure_result with revive_forward_companions_client::forward_owner_closure_returns_the_confirmation_or_complete_evidence in boundary::revive_forward_companions::only_applied_forward_publication_carries_complete_owner_evidence
}

}
