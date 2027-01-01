use crate::agent_tool_open_identity::{
    tool_open_conversation_rule, tool_open_generation_rule, tool_open_origin_rule,
    tool_open_settlement_rule, tool_open_workspace_rule,
};
use crate::restart_ready_custody::retained_runtime_binding_result;
use crate::rules::lower_hex_rule;
use crate::startup_open_rules::startup_lower_hex;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn tool_open_options_rule<
    'a, T, Read: FnOnce() -> T, Compare: FnOnce(&'a T, T) -> bool,
>(
    digest_matches: bool, requested_options: &'a T, read_options: Read,
    same_options: Compare, requested_conversation: Option<&str>, observed_conversation: Option<&str>,
    allowed: bool,
) -> bool {
    if digest_matches {
        exists |options: T, same: bool| #[trigger] read_options.ensures((), options)
            && #[trigger] same_options.ensures((requested_options, options), same)
            && allowed == (same
                && tool_open_conversation_rule(requested_conversation, observed_conversation, true))
    } else {
        !allowed
    }
}

#[verifier::prophetic]
pub open spec fn tool_open_publication_rule<R: FnOnce() -> (Option<u64>, Option<u64>)>(
    open_matches: bool, read_generations: R, allowed: bool,
) -> bool {
    if open_matches {
        tool_open_generations_ready(read_generations) && exists |generations: (Option<u64>, Option<u64>)| #[trigger] read_generations.ensures((), generations)
            && tool_open_generation_rule(generations.0, generations.1, allowed)
    } else {
        !allowed
    }
}

pub open spec fn tool_open_parents_ready(facts: OpenQualification<'_>) -> bool {
    facts.lineage_valid && !facts.stop_requested && facts.sandbox_status is Active
        && facts.workspace_status matches Some(WorkspaceStatus::Ready)
}

#[verifier::prophetic]
pub open spec fn tool_open_agent_qualification_rule<R: FnOnce() -> bool>(
    facts: OpenQualification<'_>, runtime_matches: R, allowed: bool,
) -> bool {
    if tool_open_parents_ready(facts) {
        exists |runtime: bool| #[trigger] runtime_matches.ensures((), runtime)
            && allowed == (runtime && tool_open_origin_rule(facts.originating_fence, facts.write_fence, true)
                && lower_hex_rule(facts.effect_id@, true) && lower_hex_rule(facts.request_digest@, true))
    } else {
        !allowed
    }
}

pub open spec fn tool_open_runtime_binding_valid(
    retained: RetainedRuntime<'_>, runtime: Option<ObservedOpenRuntime<'_>>,
) -> bool {
    match runtime {
        Some(live) => {
            let valid_boot = match live.boot {
                Some(boot) => boot.spec_bytes().len() == 32
                    && (forall |i: int| 0 <= i < 32 ==> startup_lower_hex(#[trigger] boot.spec_bytes()[i])),
                None => false,
            };
            retained_runtime_binding_result(retained, live.sandbox, live.generation, live.boot, true)
                && valid_boot
        },
        None => false,
    }
}

#[verifier::prophetic]
pub open spec fn tool_open_runtime_custody_rule<
    'a, R: FnOnce() -> Option<ObservedOpenRuntime<'a>>, H: FnOnce() -> Option<String>,
>(
    expected_workspace: Option<&str>, observed_workspace: Option<&str>, retained: RetainedRuntime<'_>,
    expected_home: &str, read_runtime: R, read_home: H, allowed: bool,
) -> bool {
    if tool_open_workspace_rule(expected_workspace, observed_workspace, true) {
        exists |runtime: Option<ObservedOpenRuntime<'a>>| #[trigger] read_runtime.ensures((), runtime)
            && if tool_open_runtime_binding_valid(retained, runtime) {
                exists |home: Option<String>| #[trigger] read_home.ensures((), home)
                    && allowed == (home matches Some(id) && id@ == expected_home@)
            } else {
                !allowed
            }
    } else {
        !allowed
    }
}

pub open spec fn tool_open_lease_operation(lease_operation: Option<&str>, operation: &str) -> bool {
    lease_operation matches Some(observed) && observed@ == operation@
}

#[verifier::prophetic]
pub open spec fn tool_open_restart_settlement_rule<
    'a, E, S: FnOnce() -> OpenSettlement<'a>, D: FnOnce() -> Result<bool, E>, F: FnOnce() -> Result<bool, E>,
>(
    lease_operation: Option<&str>, operation: &str, write_fence: u64, revision: u64,
    read_settlement: S, read_dispatch: D, read_finality: F, result: Result<bool, E>,
) -> bool {
    if tool_open_lease_operation(lease_operation, operation) {
        exists |settled: OpenSettlement<'a>| #[trigger] read_settlement.ensures((), settled)
            && if tool_open_settlement_rule(settled, operation, write_fence, revision, true) {
                exists |dispatch: Result<bool, E>| #[trigger] read_dispatch.ensures((), dispatch)
                    && if dispatch == Ok(true) {
                        read_finality.ensures((), result)
                    } else {
                        result == dispatch
                    }
            } else {
                result == Ok::<bool, E>(false)
            }
    } else {
        result == Ok::<bool, E>(false)
    }
}

/// A reached observation gives one complete result, including any error.
#[verifier::prophetic]
pub open spec fn tool_open_read_answers_once<T, F: FnOnce() -> T>(read: F) -> bool {
    &&& read.requires(())
    &&& exists |answer: T| #[trigger] read.ensures((), answer)
    &&& forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
            ==> first == second
}

#[verifier::prophetic]
pub open spec fn tool_open_option_answers<'a, T, R: FnOnce() -> T, C: FnOnce(&'a T, T) -> bool>(
    digest_matches: bool, requested: &'a T, read: R, compare: C,
) -> bool {
    digest_matches ==> {
        &&& tool_open_read_answers_once(read)
        &&& forall |options: T| #[trigger] read.ensures((), options) ==> {
            &&& compare.requires((requested, options))
            &&& exists |answer: bool| #[trigger] compare.ensures((requested, options), answer)
            &&& !(compare.ensures((requested, options), true) && compare.ensures((requested, options), false))
        }
    }
}

#[verifier::prophetic]
pub open spec fn tool_open_runtime_answer<R: FnOnce() -> bool>(
    facts: OpenQualification<'_>, read: R,
) -> bool {
    tool_open_parents_ready(facts) ==> tool_open_read_answers_once(read)
}

#[verifier::prophetic]
pub open spec fn tool_open_runtime_observation_answers<'a, R: FnOnce() -> Option<ObservedOpenRuntime<'a>>, H: FnOnce() -> Option<String>>(
    expected_workspace: Option<&str>, observed_workspace: Option<&str>, retained: RetainedRuntime<'_>,
    runtime: R, home: H,
) -> bool {
    tool_open_workspace_bound(expected_workspace, observed_workspace) ==> {
        &&& tool_open_read_answers_once(runtime)
        &&& forall |observed: Option<ObservedOpenRuntime<'a>>|
            #[trigger] runtime.ensures((), observed) && tool_open_runtime_binding_valid(retained, observed)
                ==> tool_open_read_answers_once(home)
    }
}

#[verifier::prophetic]
pub open spec fn tool_open_restart_answers<'a, E, S: FnOnce() -> OpenSettlement<'a>, D: FnOnce() -> Result<bool, E>, F: FnOnce() -> Result<bool, E>>(
    lease_operation: Option<&str>, operation: &str, write_fence: u64, revision: u64,
    settlement: S, dispatch: D, finality: F,
) -> bool {
    tool_open_lease_operation(lease_operation, operation) ==> {
        &&& tool_open_read_answers_once(settlement)
        &&& forall |settled: OpenSettlement<'a>| #[trigger] settlement.ensures((), settled)
            && tool_open_settlement_bound(settled, operation, write_fence, revision) ==> {
                &&& tool_open_read_answers_once(dispatch)
                &&& (tool_open_dispatch_confirmed(dispatch) ==> tool_open_read_answers_once(finality))
            }
    }
}

pub open spec fn tool_open_workspace_bound(
    expected_workspace: Option<&str>, observed_workspace: Option<&str>,
) -> bool {
    tool_open_workspace_rule(expected_workspace, observed_workspace, true)
}

pub open spec fn tool_open_settlement_bound(
    settled: OpenSettlement<'_>, operation: &str, write_fence: u64, revision: u64,
) -> bool {
    tool_open_settlement_rule(settled, operation, write_fence, revision, true)
}

#[verifier::prophetic]
pub open spec fn tool_open_dispatch_confirmed<E, D: FnOnce() -> Result<bool, E>>(
    read_dispatch: D,
) -> bool {
    read_dispatch.ensures((), Ok(true))
}

#[verifier::prophetic]
pub open spec fn tool_open_generations_ready<R: FnOnce() -> (Option<u64>, Option<u64>)>(
    read_generations: R,
) -> bool {
    &&& read_generations.requires(())
    &&& exists |answer: (Option<u64>, Option<u64>)| #[trigger] read_generations.ensures((), answer)
    &&& forall |first: (Option<u64>, Option<u64>), second: (Option<u64>, Option<u64>)|
        #[trigger] read_generations.ensures((), first) && #[trigger] read_generations.ensures((), second)
            ==> first == second
}

}
