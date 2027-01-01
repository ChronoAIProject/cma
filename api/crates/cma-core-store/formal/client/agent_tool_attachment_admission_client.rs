use cma_core_store::agent_tool_attachment_admission::{
    tool_initial_attachment, tool_live_attachment, tool_retained_attachment, InitialOpenAttachment,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use cma_core_store::agent_tool_attachment_admission::{
    tool_initial_attachment_rule,
    tool_initial_options_answer,
    tool_live_attachment_rule,
    tool_live_fence_answer,
    tool_retained_attachment_rule,
    tool_retained_fence_answers,
};
use cma_core_store::agent_tool_attachment_admission::{
    initial_tool_attachment,
};
use cma_core_store::agent_tool_attachment_admission::attachment_read_answers_once;
use vstd::prelude::*;

verus! {

proof fn disclose_attachment_read<T, R: FnOnce() -> T>(read: R, answer: T)
    requires
        read.requires(()),
        read.ensures((), answer),
        forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
    ensures attachment_read_answers_once(read),
{
    assert forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
        implies first == second by {}
}


pub fn check_tool_initial_attachment() {
    let initial = InitialOpenAttachment {
        incarnation: Some(1), status: AgentStatus::Ready, operation: None,
    };
    let options = || -> (allowed: bool) ensures allowed { true };
    proof {
        disclose_attachment_read(options, true);
    }
    let exact = tool_initial_attachment(initial, options);
    let options = || -> (allowed: bool) ensures !allowed { false };
    proof {
        disclose_attachment_read(options, false);
    }
    let wrong_options = tool_initial_attachment(initial, options);
    let prohibited = || -> (allowed: bool) requires false { true };
    let restart = tool_initial_attachment(
        InitialOpenAttachment { operation: Some(MajorOpKind::RestartAgent), ..initial }, prohibited,
    );
    assert(!wrong_options); // checks tool_initial_attachment_rule with agent_tool_attachment_admission_client::check_tool_initial_attachment in agent_tool_attachment_admission::initial_attachment_checks_options_only_after_original_identity
    assert(exact && !restart);
}

pub fn check_tool_live_attachment() {
    let initial = InitialOpenAttachment {
        incarnation: Some(1), status: AgentStatus::Starting, operation: Some(MajorOpKind::StartAgent),
    };
    let read = || -> (fence: Option<u64>) ensures fence == Some(11u64) { Some(11) };
    proof {
        disclose_attachment_read(read, Some(11u64));
    }
    let stale = tool_live_attachment(initial, 13, read);
    let read = || -> (fence: Option<u64>) ensures fence == Some(13u64) { Some(13) };
    proof {
        disclose_attachment_read(read, Some(13u64));
    }
    let exact = tool_live_attachment(initial, 13, read);
    let prohibited = || -> (fence: Option<u64>) requires false { Some(0) };
    let zero = tool_live_attachment(initial, 0, prohibited);
    assert(!stale); // checks tool_live_attachment_rule with agent_tool_attachment_admission_client::check_tool_live_attachment in agent_tool_attachment_admission::live_attachment_reads_and_matches_only_a_positive_initial_fence
    assert(exact && !zero);
}

pub fn check_tool_retained_attachment() {
    let live = |fence: u64| -> (allowed: bool) ensures allowed == (fence == 13) { fence == 13 };
    let prohibited = || -> (settled: (AgentStatus, bool, u64)) requires false {
        (AgentStatus::Ready, false, 11)
    };
    proof {
        assert(live.ensures((13u64,), true));
    }
    let current = tool_retained_attachment(13, live, prohibited);
    let live = |fence: u64| -> (allowed: bool) ensures allowed == (fence == 13) { fence == 13 };
    let settled = || -> (out: (AgentStatus, bool, u64))
        ensures out == (AgentStatus::Ready, false, 11u64) { (AgentStatus::Ready, false, 11) };
    proof {
        assert(live.ensures((11u64,), false));
        disclose_attachment_read(settled, (AgentStatus::Ready, false, 11u64));
    }
    let completed = tool_retained_attachment(11, live, settled);
    let live = |fence: u64| -> (allowed: bool) ensures allowed == (fence == 13) { fence == 13 };
    let settled = || -> (out: (AgentStatus, bool, u64))
        ensures out == (AgentStatus::Ready, false, 11u64) { (AgentStatus::Ready, false, 11) };
    proof {
        assert(live.ensures((17u64,), false));
        disclose_attachment_read(settled, (AgentStatus::Ready, false, 11u64));
    }
    let stale = tool_retained_attachment(17, live, settled);
    assert(!stale); // checks tool_retained_attachment_rule with agent_tool_attachment_admission_client::check_tool_retained_attachment in agent_tool_attachment_admission::retained_attachment_reads_completed_fence_only_after_live_refusal
    assert(current && completed);
}


/// The reached observations determine a single result.
proof fn initial_attachment_has_one_answer<R: FnOnce() -> bool>(
    attachment: InitialOpenAttachment, read: R,
    one: bool, other: bool,
)
    requires
        tool_initial_options_answer(attachment, read),
        tool_initial_attachment_rule(attachment, read, one),
        tool_initial_attachment_rule(attachment, read, other),
    ensures one == other,
{
}

/// The reached observations determine a single result.
proof fn live_attachment_has_one_answer<R: FnOnce() -> Option<u64>>(
    attachment: InitialOpenAttachment, requested: u64, read: R,
    one: bool, other: bool,
)
    requires
        tool_live_fence_answer(attachment, requested, read),
        tool_live_attachment_rule(attachment, requested, read, one),
        tool_live_attachment_rule(attachment, requested, read, other),
    ensures one == other,
{
}

/// The reached observations determine a single result.
proof fn retained_attachment_has_one_answer<L: FnOnce(u64) -> bool, S: FnOnce() -> (AgentStatus, bool, u64)>(
    requested: u64, live: L, settled: S,
    one: bool, other: bool,
)
    requires
        tool_retained_fence_answers(requested, live, settled),
        tool_retained_attachment_rule(requested, live, settled, one),
        tool_retained_attachment_rule(requested, live, settled, other),
    ensures one == other,
{
}

proof fn initial_attachment_refuses_ambiguous_options<R: FnOnce() -> bool>(
    attachment: InitialOpenAttachment, read: R,
)
    requires
        initial_tool_attachment(attachment),
        read.ensures((), true),
        read.ensures((), false),
    ensures !tool_initial_options_answer(attachment, read),
{
}

proof fn live_attachment_refuses_ambiguous_fence<R: FnOnce() -> Option<u64>>(
    attachment: InitialOpenAttachment, requested: u64, read: R, first: Option<u64>, second: Option<u64>,
)
    requires
        initial_tool_attachment(attachment),
        requested > 0,
        first != second,
        read.ensures((), first),
        read.ensures((), second),
    ensures !tool_live_fence_answer(attachment, requested, read),
{
}

proof fn retained_attachment_refuses_ambiguous_live_answer<L: FnOnce(u64) -> bool, S: FnOnce() -> (AgentStatus, bool, u64)>(
    requested: u64, live: L, settled: S,
)
    requires
        live.ensures((requested,), true),
        live.ensures((requested,), false),
    ensures !tool_retained_fence_answers(requested, live, settled),
{
}
}
