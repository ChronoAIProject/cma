use cma_operation_runner::fenced_timeout::restart_agent_rules::{restart_custody, restart_timer, CustodyLoss, RestartCustodyAction, RestartTimer};
use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    restart_provider_failure, restart_provider_reply, RestartFailure, RestartProviderError,
    RestartProviderNext,
};
use cma_operation_runner::fenced_timeout::restart_agent_rules::{
    restart_activation, restart_generation, restart_ready_action, RestartActivationAction,
    RestartReadyAction, RestartReadyWrite, RestartUnpublished,
};
use cma_operation_runner::fenced_timeout::restart_agent_rules::{restart_runtime_matches, RestartRuntime};
use vstd::prelude::*;

verus! {

pub fn restart_timer_keeps_cutoff_at_equality(remaining_ms: u64, open_timeout_ns: u128) {
    let timer = restart_timer(remaining_ms, open_timeout_ns);
    let ghost cutoff_ns = remaining_ms as int * 1_000_000;
    let ghost exact = match timer {
        RestartTimer::ExecutionCutoff { remaining_ms: selected } =>
            selected == remaining_ms && cutoff_ns <= open_timeout_ns as int,
        RestartTimer::OpenTimeout => (open_timeout_ns as int) < cutoff_ns,
    };
    let before = restart_timer(7, 6_999_999);
    let equal = restart_timer(7, 7_000_000);
    let after = restart_timer(7, 7_000_001);
    assert(exact && equal == RestartTimer::ExecutionCutoff { remaining_ms: 7 }); // checks restart_timer_result with restart_agent_client::restart_timer_keeps_cutoff_at_equality in fenced_timeout::restart_agent::restart_timeout_keeps_submillisecond_precision_and_cutoff_ties
    assert(before is OpenTimeout);
    assert(after == RestartTimer::ExecutionCutoff { remaining_ms: 7 });
    let zero = restart_timer(0, 0);
    assert(zero == RestartTimer::ExecutionCutoff { remaining_ms: 0 });
}

pub fn only_a_reached_cutoff_routes_custody_loss_to_rollback(
    loss: CustodyLoss,
    now_ms: i64,
    cutoff_ms: i64,
) {
    let action = restart_custody(loss, now_ms, cutoff_ms);
    let ghost exact = match action {
        RestartCustodyAction::Rollback => cutoff_ms <= now_ms,
        RestartCustodyAction::StaleFence => now_ms < cutoff_ms && loss is Withdrawn,
        RestartCustodyAction::Retry => now_ms < cutoff_ms && loss is Expired,
    };
    let before_withdrawn = restart_custody(CustodyLoss::Withdrawn, 9, 10);
    let before_expired = restart_custody(CustodyLoss::Expired, 9, 10);
    let tie_withdrawn = restart_custody(CustodyLoss::Withdrawn, 10, 10);
    let tie_expired = restart_custody(CustodyLoss::Expired, 10, 10);
    assert(exact && before_withdrawn is StaleFence); // checks restart_custody_result with restart_agent_client::only_a_reached_cutoff_routes_custody_loss_to_rollback in fenced_timeout::restart_agent::restart_watch_uses_the_original_cutoff_before_routing_custody_loss
    assert(before_expired is Retry);
    assert(tie_withdrawn is Rollback);
    assert(tie_expired is Rollback);
}

pub fn route_restart_provider_reply<T, E>(observed: Result<T, RestartProviderError<E>>) {
    let ghost actual = observed;
    let next = restart_provider_reply(observed);
    let ghost exact = match &next {
        RestartProviderNext::Continue(reply) => actual == Ok(*reply),
        RestartProviderNext::StaleFence => actual == Err(RestartProviderError::StaleFence),
        RestartProviderNext::Superseded => actual == Err(RestartProviderError::AccessRevoked),
        RestartProviderNext::Failure(error) => actual == Err(RestartProviderError::Other(*error)),
    };
    let success = restart_provider_reply::<(u64, u64), u64>(Ok((7, 19)));
    let stale = restart_provider_reply::<u64, u64>(Err(RestartProviderError::StaleFence));
    let revoked = restart_provider_reply::<u64, u64>(Err(RestartProviderError::AccessRevoked));
    assert(exact && stale is StaleFence); // checks restart_provider_reply_result with restart_agent_client::route_restart_provider_reply in fenced_timeout::restart_agent::restart_provider_samples_clock_only_for_other_failures
    assert(success == RestartProviderNext::Continue((7u64, 19u64)));
    assert(revoked is Superseded);
}

pub fn route_restart_provider_failure<E, C>(error: E, cutoff_ms: i64, observed: Result<i64, C>) {
    let ghost actual_error = error;
    let ghost actual_clock = observed;
    let next = restart_provider_failure(error, cutoff_ms, observed);
    let ghost exact = match &next {
        Err(clock_error) => actual_clock == Err(*clock_error),
        Ok(failure) => failure.error == actual_error && match actual_clock {
            Ok(now_ms) => failure.reached_cutoff == (cutoff_ms <= now_ms),
            Err(_) => false,
        },
    };
    let before = restart_provider_failure(41u64, 20, Ok::<i64, u64>(19));
    let tie = restart_provider_failure(41u64, 20, Ok::<i64, u64>(20));
    let clock_error = restart_provider_failure(41u64, 20, Err(7u64));
    assert(exact && tie == Ok::<RestartFailure<u64>, u64>(RestartFailure { error: 41, reached_cutoff: true })); // checks restart_provider_failure_result with restart_agent_client::route_restart_provider_failure in fenced_timeout::restart_agent::restart_provider_failure_preserves_the_cutoff_and_clock_error
    assert(before == Ok::<RestartFailure<u64>, u64>(RestartFailure { error: 41, reached_cutoff: false }));
    assert(clock_error == Err(7u64));
}

pub fn existing_restart_generation_advances_once(recorded: Option<u64>) {
    let next = restart_generation(recorded);
    let ghost exact = match recorded {
        Some(value) if value < u64::MAX => next is Some && next->Some_0 as int == value as int + 1,
        _ => next is None,
    };
    let missing = restart_generation(None);
    let exhausted = restart_generation(Some(u64::MAX));
    let last = restart_generation(Some(u64::MAX - 1));
    assert(exact && missing is None); // checks restart_generation_result with restart_agent_client::existing_restart_generation_advances_once in fenced_timeout::restart_agent::restart_generation_requires_an_existing_successor
    assert(exhausted is None);
    assert(last == Some(u64::MAX));
}

pub fn only_an_applied_restart_activates<E>(observed: Result<RestartReadyWrite, E>) {
    let ghost write = observed;
    let next = restart_ready_action(observed);
    let ghost exact = match &next {
        RestartReadyAction::Activate => write == Ok(RestartReadyWrite::Applied),
        RestartReadyAction::Release(RestartUnpublished::StaleFence) =>
            write == Ok(RestartReadyWrite::StaleFence),
        RestartReadyAction::Release(RestartUnpublished::Superseded) =>
            write == Ok(RestartReadyWrite::Superseded),
        RestartReadyAction::Release(RestartUnpublished::Failed(error)) => write == Err(*error),
    };
    let applied = restart_ready_action::<u64>(Ok(RestartReadyWrite::Applied));
    let superseded = restart_ready_action::<u64>(Ok(RestartReadyWrite::Superseded));
    let refused = restart_ready_action::<u64>(Err(71));
    assert(exact && superseded == RestartReadyAction::Release(RestartUnpublished::Superseded)); // checks restart_ready_action_result with restart_agent_client::only_an_applied_restart_activates in fenced_timeout::restart_agent::restart_superseded_releases_before_sampling_the_cutoff
    assert(applied is Activate);
    assert(refused == RestartReadyAction::Release(RestartUnpublished::Failed(71)));
}

pub fn restart_activation_followup_matches_its_result<E>(activated: Result<(), E>) {
    let ghost actual = activated;
    let action = restart_activation(activated);
    let applied = restart_activation::<u64>(Ok(()));
    let lost = restart_activation::<u64>(Err(71));
    assert(((action is Recover) == (actual is Err)) && lost is Recover); // checks restart_activation_result with restart_agent_client::restart_activation_followup_matches_its_result in fenced_timeout::restart_agent::restart_activation_runs_only_its_selected_followup
    assert(applied == RestartActivationAction::RecordChoices);
}

pub fn restart_receiver_needs_all_retained_coordinates(
    retained: RestartRuntime<'_>,
    observed: Option<RestartRuntime<'_>>,
) {
    let ghost expected = retained;
    let ghost actual = observed;
    let matches = restart_runtime_matches(retained, observed);
    let ghost exact = match actual {
        Some(identity) => matches == (expected.sandbox@ == identity.sandbox@
            && expected.generation == identity.generation
            && expected.home@ == identity.home@
            && expected.boot@ == identity.boot@),
        None => !matches,
    };
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("home");
        reveal_strlit("boot");
        reveal_strlit("other");
    }
    let expected = RestartRuntime { sandbox: "sandbox", generation: 7, home: "home", boot: "boot" };
    let ready = restart_runtime_matches(expected, Some(expected));
    let other_boot = restart_runtime_matches(expected, Some(RestartRuntime { boot: "other", ..expected }));
    let unknown = restart_runtime_matches(expected, None);
    assert(exact && !other_boot); // checks restart_runtime_matches_result with restart_agent_client::restart_receiver_needs_all_retained_coordinates in fenced_timeout::restart_agent::restart_requires_every_retained_runtime_coordinate
    assert(ready && !unknown);
}

}
