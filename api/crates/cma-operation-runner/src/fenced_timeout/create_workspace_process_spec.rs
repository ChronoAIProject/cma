verus! {

pub open spec fn workspace_process_open_result<B,E>(model: Result<(),E>, delivered: bool, credential_ready: bool, agent_processes: u16, binding: Option<B>, result: Result<B,WorkspaceProcessError<E>>) -> bool {
    let inconsistent = delivered && !credential_ready && agent_processes > 0;
    &&& (result is Ok <==> model is Ok && !inconsistent && binding is Some)
    &&& (result matches Ok(selected) ==> binding == Some(selected))
    &&& (result matches Err(WorkspaceProcessError::Model(_)) <==> model is Err)
    &&& (result matches Err(WorkspaceProcessError::Model(error)) ==> model == Err(error))
    &&& (result == Err(WorkspaceProcessError::Invalid) <==> model is Ok && (inconsistent || binding is None))
}

pub open spec fn workspace_process_home_result<H>(sandbox: &str, generation: Option<u64>, attached: Option<H>, result: Option<WorkspaceProcessHome<'_,H>>) -> bool {
    &&& (result is Some <==> generation is Some && attached is Some)
    &&& (result matches Some(plan) ==> sandbox@ == plan.sandbox@ && generation == Some(plan.generation) && attached == Some(plan.home))
}

pub open spec fn workspace_process_request_result<I,E>(selected: WorkspaceProcessHome<'_,Result<I,E>>, result: Option<WorkspaceProcessHome<'_,I>>) -> bool {
    &&& (result is Some <==> selected.home is Ok)
    &&& (result matches Some(plan) ==> selected.sandbox@ == plan.sandbox@ && selected.generation == plan.generation && selected.home == Ok(plan.home))
}

pub open spec fn workspace_process_match_result<E>(validation: Result<(),E>, stored: Option<&str>, observed: &str, result: Option<bool>) -> bool {
    let matches = stored is None || (stored matches Some(boot) && boot@ == observed@);
    &&& (result is None <==> validation is Err)
    &&& (result matches Some(same) ==> validation is Ok && same == matches)
    &&& (result is Some <==> validation is Ok)
}

}
