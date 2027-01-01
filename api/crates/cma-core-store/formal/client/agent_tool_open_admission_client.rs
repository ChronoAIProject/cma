use cma_core_store::agent_tool_open_admission::{
    tool_open_agent_qualified, tool_open_is_published, tool_open_options_match,
    tool_open_restart_settled, tool_open_runtime_matches, ObservedOpenRuntime, OpenQualification,
};
use cma_core_store::agent_tool_open_identity::OpenSettlement;
use cma_core_store::restart_ready_custody::RetainedRuntime;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_tool_open_options() {
    let read = || -> (options: u64) ensures options == 11u64 { 11 };
    let same = |requested: &u64, observed: u64| -> (equal: bool)
        ensures equal == (*requested == observed) { *requested == observed };
    let missing_resume = tool_open_options_match(true, &11, read, same, Some("requested"), None);
    let read = || -> (options: u64) ensures options == 11u64 { 11 };
    let same = |requested: &u64, observed: u64| -> (equal: bool)
        ensures equal == (*requested == observed) { *requested == observed };
    let fresh = tool_open_options_match(true, &11, read, same, None, Some("previous"));
    let read = || -> (options: u64) requires false { 11 };
    let same = |requested: &u64, observed: u64| -> (equal: bool)
        requires false { *requested == observed };
    let invalid_digest = tool_open_options_match(false, &11, read, same, None, None);
    assert(!missing_resume); // checks tool_open_options_rule with agent_tool_open_admission_client::check_tool_open_options in agent_tool_open_admission::open_options_keep_the_requested_conversation_and_lazy_options
    assert(fresh && !invalid_digest);
}

pub fn check_tool_open_publication() {
    let generations = || -> (out: (Option<u64>, Option<u64>))
        ensures out == (Some(15u64), Some(16u64)) { (Some(15), Some(16)) };
    proof {
        assert(generations.requires(()));
        assert(generations.ensures((), (Some(15u64), Some(16u64))));
        assert forall |first: (Option<u64>, Option<u64>), second: (Option<u64>, Option<u64>)|
            #[trigger] generations.ensures((), first) && #[trigger] generations.ensures((), second)
            implies first == second by {}
    }
    let stale = tool_open_is_published(true, generations);
    let generations = || -> (out: (Option<u64>, Option<u64>))
        ensures out == (Some(16u64), Some(16u64)) { (Some(16), Some(16)) };
    proof {
        assert(generations.requires(()));
        assert(generations.ensures((), (Some(16u64), Some(16u64))));
        assert forall |first: (Option<u64>, Option<u64>), second: (Option<u64>, Option<u64>)|
            #[trigger] generations.ensures((), first) && #[trigger] generations.ensures((), second)
            implies first == second by {}
    }
    let exact = tool_open_is_published(true, generations);
    let unavailable = || -> (out: (Option<u64>, Option<u64>))
        requires false { (None, None) };
    let unmatched = tool_open_is_published(false, unavailable);
    assert(!stale); // checks tool_open_publication_rule with agent_tool_open_admission_client::check_tool_open_publication in agent_tool_open_admission::published_open_needs_the_same_present_generation
    assert(exact && !unmatched);
}

pub fn check_tool_open_agent_qualification() {
    let effect_id = [b'a'; 64];
    let foreign_digest = [b'a'; 63];
    let facts = OpenQualification {
        lineage_valid: true, stop_requested: false,
        workspace_status: Some(WorkspaceStatus::Ready), sandbox_status: SandboxStatus::Active,
        originating_fence: 7, write_fence: 8,
        effect_id: &effect_id, request_digest: &foreign_digest,
    };
    let runtime = || -> (ok: bool) ensures ok { true };
    let wrong_digest = tool_open_agent_qualified(facts, runtime);
    let facts = OpenQualification {
        lineage_valid: true, stop_requested: true,
        workspace_status: Some(WorkspaceStatus::Ready), sandbox_status: SandboxStatus::Active,
        originating_fence: 7, write_fence: 8,
        effect_id: &effect_id, request_digest: &effect_id,
    };
    let unavailable = || -> (ok: bool) requires false { false };
    let stopping = tool_open_agent_qualified(facts, unavailable);
    assert(!wrong_digest); // checks tool_open_agent_qualification_rule with agent_tool_open_admission_client::check_tool_open_agent_qualification in agent_tool_open_admission::qualified_open_needs_both_digests_and_current_parents
    assert(!stopping);
}

pub fn check_tool_open_runtime_custody() {
    let boot = "00000000000000000000000000000000";
    let retained = RetainedRuntime { sandbox: "sandbox", generation: 9, boot };
    let binding = ObservedOpenRuntime { sandbox: "sandbox", generation: Some(9), boot: Some(boot) };
    let runtime = || -> (out: Option<ObservedOpenRuntime<'static>>) ensures out == Some(binding) { Some(binding) };
    let read_home = || -> (out: Option<String>) ensures out.is_none() { None };
    let missing_home = tool_open_runtime_matches(Some("workspace"), Some("workspace"), retained, "home", runtime, read_home);
    let runtime = || -> (out: Option<ObservedOpenRuntime<'static>>) requires false { None };
    let read_home = || -> (out: Option<String>) requires false { None };
    let foreign_workspace = tool_open_runtime_matches(Some("workspace"), Some("foreign"), retained, "home", runtime, read_home);
    proof { reveal_strlit("00000000000000000000000000000000"); reveal_strlit("workspace"); reveal_strlit("foreign"); }
    assert(!missing_home); // checks tool_open_runtime_custody_rule with agent_tool_open_admission_client::check_tool_open_runtime_custody in agent_tool_open_admission::runtime_checks_workspace_and_boot_before_reading_home
    assert(!foreign_workspace);
}

pub fn check_tool_open_restart_settlement() {
    let settlement = OpenSettlement { operation: Some("op"), fence: Some(19), generation: Some(29) };
    let read = || -> (out: OpenSettlement<'static>) ensures out == settlement { settlement };
    let dispatch = || -> (out: Result<bool, u64>) ensures out == Ok(true) { Ok(true) };
    let finality = || -> (out: Result<bool, u64>) ensures out == Err(41u64) { Err(41) };
    let rejected = tool_open_restart_settled(Some("op"), "op", 19, 30, read, dispatch, finality);
    let read = || -> (out: OpenSettlement<'static>) ensures out == settlement { settlement };
    let dispatch = || -> (out: Result<bool, u64>) ensures out == Err(17u64) { Err(17) };
    let finality = || -> (out: Result<bool, u64>) requires false { Ok(true) };
    let first_error = tool_open_restart_settled(Some("op"), "op", 19, 30, read, dispatch, finality);
    assert(rejected == Err(41u64)); // checks tool_open_restart_settlement_rule with agent_tool_open_admission_client::check_tool_open_restart_settlement in agent_tool_open_admission::restart_settlement_keeps_the_first_reached_error
    assert(first_error == Err(17u64));
}

}
