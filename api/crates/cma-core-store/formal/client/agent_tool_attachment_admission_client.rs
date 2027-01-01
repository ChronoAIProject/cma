use cma_core_store::agent_tool_attachment_admission::{
    tool_initial_attachment, tool_live_attachment, tool_retained_attachment, InitialOpenAttachment,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

pub fn check_tool_initial_attachment() {
    let initial = InitialOpenAttachment {
        incarnation: Some(1), status: AgentStatus::Ready, operation: None,
    };
    let options = || -> (allowed: bool) ensures allowed { true };
    let exact = tool_initial_attachment(initial, options);
    let options = || -> (allowed: bool) ensures !allowed { false };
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
    let stale = tool_live_attachment(initial, 13, read);
    let read = || -> (fence: Option<u64>) ensures fence == Some(13u64) { Some(13) };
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
    let current = tool_retained_attachment(13, live, prohibited);
    let live = |fence: u64| -> (allowed: bool) ensures allowed == (fence == 13) { fence == 13 };
    let settled = || -> (out: (AgentStatus, bool, u64))
        ensures out == (AgentStatus::Ready, false, 11u64) { (AgentStatus::Ready, false, 11) };
    let completed = tool_retained_attachment(11, live, settled);
    let live = |fence: u64| -> (allowed: bool) ensures allowed == (fence == 13) { fence == 13 };
    let settled = || -> (out: (AgentStatus, bool, u64))
        ensures out == (AgentStatus::Ready, false, 11u64) { (AgentStatus::Ready, false, 11) };
    let stale = tool_retained_attachment(17, live, settled);
    assert(!stale); // checks tool_retained_attachment_rule with agent_tool_attachment_admission_client::check_tool_retained_attachment in agent_tool_attachment_admission::retained_attachment_reads_completed_fence_only_after_live_refusal
    assert(current && completed);
}

}
