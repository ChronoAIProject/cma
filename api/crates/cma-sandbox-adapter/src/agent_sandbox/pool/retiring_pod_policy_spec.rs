verus! {

pub open spec fn retiring_pod_owner_rule(
    namespace: &str, name: &str, uid: &str, observed_namespace: Option<&str>,
    observed_name: &str, owner_count: usize, owner: PodOwner<'_>, result: bool,
) -> bool {
    result <==> {
        &&& observed_namespace is Some
        &&& observed_namespace->Some_0@ == namespace@
        &&& (observed_name@, owner.name@, owner.uid@) == (name@, name@, uid@)
        &&& owner_count == 1
        &&& owner.controller == Some(true)
        &&& (owner.api_version@, owner.kind@) == ("agents.x-k8s.io/v1beta1"@, "Sandbox"@)
    }
}

pub open spec fn retiring_init_container_rule(
    restart_policy: Option<&str>, lifecycle: bool, result: bool,
) -> bool {
    !result <==> lifecycle || (restart_policy is Some && restart_policy->Some_0@ == "Always"@)
}

pub open spec fn retiring_init_container_safe(container: InitContainer<'_>) -> bool {
    retiring_init_container_rule(container.restart_policy, container.lifecycle, true)
}

pub open spec fn retiring_init_containers_rule(containers: Seq<InitContainer<'_>>, result: bool) -> bool {
    let all_safe = forall |i: int| 0 <= i < containers.len()
        ==> retiring_init_container_safe(#[trigger] containers[i]);
    result == all_safe
}

pub open spec fn retiring_pod_spec_rule(spec: PodStopSpec<'_>, supervisor: &str, result: bool) -> bool {
    let runtime_eligible = {
        &&& spec.container_count == 1
        &&& spec.runtime_name is Some
        &&& spec.runtime_name->Some_0@ == "runtime"@
        &&& spec.command is Some
        &&& spec.command->Some_0@ == supervisor@
        &&& !(spec.lifecycle || spec.shared_process_namespace || spec.host_pid)
        &&& spec.grace_seconds is Some
        &&& spec.grace_seconds->Some_0 > 15
    };
    if runtime_eligible {
        retiring_init_containers_rule(spec.init_containers@, result)
    } else {
        !result
    }
}

pub open spec fn retiring_stop_deadline_rule(
    deadline: Option<(i64, i64)>, grace: Option<i64>, result: bool,
) -> bool {
    result <==> match deadline {
        None => true,
        Some((deadline, now)) => deadline as int > now as int + 15
            && grace is Some && grace->Some_0 > 15,
    }
}

pub open spec fn retiring_stop_error_rule(
    code: Option<u16>, deleting: bool, result: RetiringStopErrorAction,
) -> bool {
    let ignored = code == Some(403) || (deleting && code == Some(404));
    let changed = deleting && (code == Some(409) || code == Some(412));
    &&& (result is Skip) <==> ignored
    &&& (result is Changed) <==> changed
    &&& (result is Kubernetes) <==> !(ignored || changed)
}

pub open spec fn fenced_delete_token_rule(token: Option<&str>, result: bool) -> bool {
    result <==> (token is Some && token->Some_0@.len() > 0)
}

}
