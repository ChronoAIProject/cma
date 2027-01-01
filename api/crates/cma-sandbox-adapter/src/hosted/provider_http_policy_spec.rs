use super::reply_policy::hosted_failure_class_rule;

verus! {

pub open spec fn control_body_length_rule(length: Option<u64>, limit: usize, allowed: bool) -> bool {
    allowed <==> length is None || length->Some_0 as int <= limit as int
}
pub open spec fn control_body_chunk_rule(held: usize, incoming: usize, limit: usize, allowed: bool) -> bool {
    allowed <==> incoming == 0 || held as int + incoming as int <= limit as int
}
pub open spec fn control_http_status_rule(code: u16, route: ControlStatus) -> bool {
    match route {
        ControlStatus::Success => 200 <= code <= 299,
        ControlStatus::Unavailable => code == 429 || 500 <= code <= 599,
        ControlStatus::Rejected => !(200 <= code <= 299) && code != 429 && !(500 <= code <= 599),
    }
}
pub open spec fn checkout_refusal_code_rule(route: ProviderMutationRoute<'_>, code: Option<&str>) -> bool {
    match route {
        ProviderMutationRoute::OpenComplete => code is Some && code->Some_0@ == "agent_worktree_checkout_retained"@,
        ProviderMutationRoute::PurgeSlot(_) => code is Some && code->Some_0@ == "agent_purge_checkout_retained"@,
        _ => code is None,
    }
}
pub open spec fn mutation_class_admitted(class: HostedFailureClass, code: &str) -> bool {
    match class {
        HostedFailureClass::Rejected => false,
        HostedFailureClass::Unavailable => code@.len() != 0,
        _ => true,
    }
}
pub open spec fn mutation_http_failure_rule(status: u16, tag: &str, code: &str, detail: &str, retryable: bool, install_skill: bool, checkout: Option<&str>, route: MutationFailureRoute) -> bool {
    if !(status == 400 || status == 503) || tag@ != "failure"@ || retryable != (status == 503) {
        route == MutationFailureRoute::None
    } else if !retryable && checkout is Some && checkout->Some_0@ == code@ && detail@.len() != 0 {
        route == MutationFailureRoute::Checkout
    } else if !retryable && (code@ == "runtime_mutation_replay_mismatch"@ || code@ == "mutation_authority_conflict"@) {
        route == MutationFailureRoute::ExactConflict
    } else {
        match route {
            MutationFailureRoute::Classified(class) => hosted_failure_class_rule(code, detail, retryable, install_skill, class) && mutation_class_admitted(class, code),
            MutationFailureRoute::None =>
                hosted_failure_class_rule(code, detail, retryable, install_skill, HostedFailureClass::Rejected)
                || (code@.len() == 0 && hosted_failure_class_rule(code, detail, retryable, install_skill, HostedFailureClass::Unavailable)),
            _ => false,
        }
    }
}
pub open spec fn workspace_discard_rule(expected: (&str, &str, &str, u64), observed: (&str, &str, &str, u64), matches: bool) -> bool {
    matches <==> expected.0@ == observed.0@ && expected.1@ == observed.1@ && expected.2@ == observed.2@ && expected.3 == observed.3
}

pub open spec fn mutation_failure_status_rule(status: u16, allowed: bool) -> bool {
    allowed <==> status == 400 || status == 503
}

}
