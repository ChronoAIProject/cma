use cma_core_store::agent_tool_open_admission::{
    tool_open_agent_qualified, tool_open_is_published, tool_open_options_match,
    tool_open_restart_settled, tool_open_runtime_matches, ObservedOpenRuntime, OpenQualification,
};
use cma_core_store::agent_tool_open_admission::{tool_open_generations_ready, tool_open_publication_rule};
use cma_core_store::agent_tool_open_identity::{tool_open_generation_rule, OpenSettlement};
use cma_core_store::restart_ready_custody::RetainedRuntime;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use cma_core_store::agent_tool_open_admission::{
    tool_open_agent_qualification_rule,
    tool_open_option_answers,
    tool_open_options_rule,
    tool_open_restart_answers,
    tool_open_restart_settlement_rule,
    tool_open_runtime_answer,
    tool_open_runtime_custody_rule,
    tool_open_runtime_observation_answers,
};
use cma_core_store::agent_tool_open_admission::{
    tool_open_parents_ready,
    tool_open_settlement_bound,
};
use cma_core_store::agent_tool_open_admission::tool_open_read_answers_once;
use vstd::prelude::*;

verus! {

proof fn disclose_tool_open_read<T, R: FnOnce() -> T>(read: R, answer: T)
    requires
        read.requires(()),
        read.ensures((), answer),
        forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
    ensures tool_open_read_answers_once(read),
{
    assert forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
        implies first == second by {}
}


pub fn check_tool_open_options() {
    let read = || -> (options: u64) ensures options == 11u64 { 11 };
    let same = |requested: &u64, observed: u64| -> (equal: bool)
        ensures equal == (*requested == observed) { *requested == observed };
    proof {
        disclose_tool_open_read(read, 11u64);
        assert(same.ensures((&11u64, 11u64), true));
    }
    let missing_resume = tool_open_options_match(true, &11, read, same, Some("requested"), None);
    let read = || -> (options: u64) ensures options == 11u64 { 11 };
    let same = |requested: &u64, observed: u64| -> (equal: bool)
        ensures equal == (*requested == observed) { *requested == observed };
    proof {
        disclose_tool_open_read(read, 11u64);
        assert(same.ensures((&11u64, 11u64), true));
    }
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
    proof {
        disclose_tool_open_read(runtime, true);
    }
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
    proof {
        disclose_tool_open_read(runtime, Some(binding));
        disclose_tool_open_read(read_home, None::<String>);
    }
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
    proof {
        disclose_tool_open_read(read, settlement);
        disclose_tool_open_read(dispatch, Ok::<bool, u64>(true));
        disclose_tool_open_read(finality, Err::<bool, u64>(41));
    }
    let rejected = tool_open_restart_settled(Some("op"), "op", 19, 30, read, dispatch, finality);
    let read = || -> (out: OpenSettlement<'static>) ensures out == settlement { settlement };
    let dispatch = || -> (out: Result<bool, u64>) ensures out == Err(17u64) { Err(17) };
    let finality = || -> (out: Result<bool, u64>) requires false { Ok(true) };
    proof {
        disclose_tool_open_read(read, settlement);
        disclose_tool_open_read(dispatch, Err::<bool, u64>(17));
    }
    let first_error = tool_open_restart_settled(Some("op"), "op", 19, 30, read, dispatch, finality);
    assert(rejected == Err(41u64)); // checks tool_open_restart_settlement_rule with agent_tool_open_admission_client::check_tool_open_restart_settlement in agent_tool_open_admission::restart_settlement_keeps_the_first_reached_error
    assert(first_error == Err(17u64));
}


/// The reached observations determine a single result.
proof fn tool_open_options_have_one_answer<'a, T, R: FnOnce() -> T, C: FnOnce(&'a T, T) -> bool>(
    digest: bool, requested: &'a T, read: R, compare: C, request: Option<&str>, observed: Option<&str>,
    one: bool, other: bool,
)
    requires
        tool_open_option_answers(digest, requested, read, compare),
        tool_open_options_rule(digest, requested, read, compare, request, observed, one),
        tool_open_options_rule(digest, requested, read, compare, request, observed, other),
    ensures one == other,
{
}

/// The reached observations determine a single result.
proof fn tool_open_runtime_qualification_has_one_answer<R: FnOnce() -> bool>(
    facts: OpenQualification<'_>, read: R,
    one: bool, other: bool,
)
    requires
        tool_open_runtime_answer(facts, read),
        tool_open_agent_qualification_rule(facts, read, one),
        tool_open_agent_qualification_rule(facts, read, other),
    ensures one == other,
{
}

/// The reached observations determine a single result.
proof fn tool_open_runtime_custody_has_one_answer<'a, R: FnOnce() -> Option<ObservedOpenRuntime<'a>>, H: FnOnce() -> Option<String>>(
    expected: Option<&str>, observed: Option<&str>, retained: RetainedRuntime<'_>,
    expected_home: &str, runtime: R, home: H,
    one: bool, other: bool,
)
    requires
        tool_open_runtime_observation_answers(expected, observed, retained, runtime, home),
        tool_open_runtime_custody_rule(expected, observed, retained, expected_home, runtime, home, one),
        tool_open_runtime_custody_rule(expected, observed, retained, expected_home, runtime, home, other),
    ensures one == other,
{
}

/// The reached observations determine a single result.
proof fn tool_open_restart_settlement_has_one_answer<'a, E, S: FnOnce() -> OpenSettlement<'a>, D: FnOnce() -> Result<bool, E>, F: FnOnce() -> Result<bool, E>>(
    lease: Option<&str>, operation: &str, fence: u64, revision: u64, settlement: S, dispatch: D, finality: F,
    one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        tool_open_restart_answers(lease, operation, fence, revision, settlement, dispatch, finality),
        tool_open_restart_settlement_rule(lease, operation, fence, revision, settlement, dispatch, finality, one),
        tool_open_restart_settlement_rule(lease, operation, fence, revision, settlement, dispatch, finality, other),
    ensures one == other,
{
}

proof fn open_options_refuse_ambiguous_comparison<'a, T, R: FnOnce() -> T, C: FnOnce(&'a T, T) -> bool>(
    requested: &'a T, options: T, read: R, compare: C,
)
    requires
        read.ensures((), options),
        compare.ensures((requested, options), true),
        compare.ensures((requested, options), false),
    ensures !tool_open_option_answers(true, requested, read, compare),
{
}

proof fn open_agent_refuses_ambiguous_runtime<R: FnOnce() -> bool>(
    facts: OpenQualification<'_>, runtime: R,
)
    requires
        tool_open_parents_ready(facts),
        runtime.ensures((), true),
        runtime.ensures((), false),
    ensures !tool_open_runtime_answer(facts, runtime),
{
}

proof fn open_runtime_refuses_ambiguous_binding<'a, R: FnOnce() -> Option<ObservedOpenRuntime<'a>>, H: FnOnce() -> Option<String>>(
    workspace: &str, retained: RetainedRuntime<'_>, runtime: R, home: H,
    first: Option<ObservedOpenRuntime<'a>>, second: Option<ObservedOpenRuntime<'a>>,
)
    requires
        first != second,
        runtime.ensures((), first),
        runtime.ensures((), second),
    ensures !tool_open_runtime_observation_answers(Some(workspace), Some(workspace), retained, runtime, home),
{
}

proof fn restart_settlement_refuses_ambiguous_dispatch<'a, E, S: FnOnce() -> OpenSettlement<'a>, D: FnOnce() -> Result<bool, E>, F: FnOnce() -> Result<bool, E>>(
    operation: &str, fence: u64, revision: u64, settled: OpenSettlement<'a>, settlement: S, dispatch: D, finality: F, error: E,
)
    requires
        settlement.ensures((), settled),
        tool_open_settlement_bound(settled, operation, fence, revision),
        dispatch.ensures((), Ok(true)),
        dispatch.ensures((), Err(error)),
    ensures !tool_open_restart_answers(Some(operation), operation, fence, revision, settlement, dispatch, finality),
{
}

proof fn one_publication<R: FnOnce() -> (Option<u64>, Option<u64>)>(
    open: bool, read: R, first: bool, second: bool,
)
    requires
        open ==> tool_open_generations_ready(read),
        tool_open_publication_rule(open, read, first),
        tool_open_publication_rule(open, read, second),
    ensures first == second,
{
    if open {
        let a = choose |pair: (Option<u64>, Option<u64>)|
            #[trigger] read.ensures((), pair) && tool_open_generation_rule(pair.0, pair.1, first);
        let b = choose |pair: (Option<u64>, Option<u64>)|
            #[trigger] read.ensures((), pair) && tool_open_generation_rule(pair.0, pair.1, second);
        assert(a == b);
    }
}

pub fn weak_generation_pair_is_rejected_when_reached() {
    let loose = || -> (generation: (Option<u64>, Option<u64>)) ensures true { (None, None) };
    assert(!tool_open_generations_ready(loose)) by {
        assert(loose.ensures((), (Some(1u64), Some(1u64))));
        assert(loose.ensures((), (Some(1u64), None)));
    }
    let unmatched = tool_open_is_published(false, loose);
    assert(!unmatched);
}

}
