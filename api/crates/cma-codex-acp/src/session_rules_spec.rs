verus! {

pub open spec fn init_should_queue_rule<T>(state: &InitPhase<T>, result: bool) -> bool {
    result <==> state is Idle || state is Failed
}

pub open spec fn init_finished_rule<T>(outcome: &Result<T, ()>, result: &InitPhase<T>) -> bool {
    match outcome {
        Ok(process) => result == &InitPhase::Ready(*process),
        Err(()) => result is Failed,
    }
}

pub open spec fn init_can_read_rule<T>(state: &InitPhase<T>, result: bool) -> bool {
    !result <==> state is Starting
}

pub open spec fn init_process_rule<T>(state: &InitPhase<T>, result: &Option<T>) -> bool {
    &&& result is Some <==> state is Ready
    &&& result matches Some(process) ==> state == &InitPhase::Ready(*process)
}

pub open spec fn session_access_rule(refreshing: bool, observed: Option<bool>, result: SessionAccess) -> bool {
    &&& result is Refreshing <==> refreshing
    &&& result is ObserveSession <==> !refreshing && observed is None
    &&& result is Missing <==> !refreshing && observed == Some(false)
    &&& result is Allowed <==> !refreshing && observed == Some(true)
}

pub open spec fn release_close_fence_rule(observed: Option<usize>, result: ReleasedCloseFence) -> bool {
    &&& result is Missing <==> observed is None
    &&& result is Remove <==> (observed matches Some(count) && count <= 1)
    &&& result matches ReleasedCloseFence::Keep(left) ==> (
        left > 0 && (observed matches Some(count) && left as int + 1 == count)
    )
}

pub open spec fn session_closing_rule(observed: Option<usize>, result: bool) -> bool {
    result <==> (observed matches Some(count) && count > 0)
}

pub open spec fn purge_persist_rule(observed: Option<bool>, result: bool) -> bool {
    result <==> observed == Some(true)
}

pub open spec fn session_probe_rule(
    entry: Option<(&str, u64)>, generation: Option<u64>, closing: bool,
    result: &SessionProbeFields<'_>,
) -> bool {
    &&& result.closing == closing
    &&& (generation matches Some(gen) ==> result.generation == gen)
    &&& (generation is None ==> result.generation == 0)
    &&& result.exists <==> entry is Some
    &&& (entry matches Some((cwd, instance)) ==> result.cwd == Some(cwd) && result.instance == instance)
    &&& (entry is None ==> result.cwd is None && result.instance == 0)
}


pub open spec fn session_config_rule(id: &str, result: SessionConfig<'_>) -> bool {
    &&& result is ReasoningEffort <==> id@ == "reasoning_effort"@
    &&& result is Model <==> id@ == "model"@
    &&& (result matches SessionConfig::Unknown(unknown) ==> unknown == id)
}

pub open spec fn provider_request_rule(method: &str, result: ProviderRequest<'_>) -> bool {
    let approval = method@ == "item/commandExecution/requestApproval"@
        || method@ == "item/fileChange/requestApproval"@;
    &&& result is Refresh <==> method@ == "account/chatgptAuthTokens/refresh"@
    &&& result is Approval <==> approval
    &&& (result matches ProviderRequest::Approval(native) ==> native == method)
    &&& (result matches ProviderRequest::Unknown(native) ==> native == method)
}


pub open spec fn first_exact_name_rule(names: Seq<&str>, requested: &str, result: Option<usize>) -> bool {
    match result {
        Some(index) => 0 <= index < names.len() && names[index as int]@ == requested@
            && forall |prior: int| 0 <= prior < index ==> (#[trigger] names[prior])@ != requested@,
        None => forall |index: int| 0 <= index < names.len() ==> (#[trigger] names[index])@ != requested@,
    }
}

pub open spec fn reasoning_effort_rule(cache: Option<&[&str]>, value: &str, result: bool) -> bool {
    match cache {
        Some(efforts) => result <==> efforts@.len() == 0
            || exists |i: int| 0 <= i < efforts@.len() && (#[trigger] efforts@[i])@ == value@,
        None => result <==> value@ == "low"@ || value@ == "medium"@ || value@ == "high"@ || value@ == "xhigh"@,
    }
}


pub open spec fn initialize_admission_rule(previously_initialized: bool, result: bool) -> bool {
    result != previously_initialized
}

pub open spec fn session_instance_rule(selected: u64, observed: u64, result: bool) -> bool {
    result <==> selected == observed
}

}
