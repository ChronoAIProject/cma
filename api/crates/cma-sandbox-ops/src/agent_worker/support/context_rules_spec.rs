verus! {

pub open spec fn context_parent_read_rule<S, W, T, E>(
    sandbox: Result<Option<S>, E>, workspace: Result<Option<W>, E>,
    worktree: Result<Option<T>, E>, result: Result<(S, W, T), AgentContextParentError<E>>,
) -> bool {
    let sandbox_ready = sandbox is Ok && sandbox->Ok_0 is Some;
    let workspace_ready = workspace is Ok && workspace->Ok_0 is Some;
    match result {
        Ok((s, w, t)) => sandbox == Ok(Some(s)) && workspace == Ok(Some(w)) && worktree == Ok(Some(t)),
        Err(AgentContextParentError::Missing) =>
            sandbox == Ok(None) || (sandbox_ready && workspace == Ok(None))
                || (sandbox_ready && workspace_ready && worktree == Ok(None)),
        Err(AgentContextParentError::Store(error)) =>
            sandbox == Err(error) || (sandbox_ready && workspace == Err(error))
                || (sandbox_ready && workspace_ready && worktree == Err(error)),
    }
}

pub open spec fn context_restore_check_rule(status: SandboxStatus, result: bool) -> bool {
    result == (status == SandboxStatus::Rotating)
}

pub open spec fn context_parent_admission_rule(
    status: SandboxStatus, restored: Option<bool>, checkpoint: bool, result: AgentContextAdmission,
) -> bool {
    let updating = status == SandboxStatus::Rotating && restored != Some(true);
    (result == AgentContextAdmission::Updating <==> updating)
        && (result == AgentContextAdmission::Checkpoint <==> !updating && checkpoint)
        && (result == AgentContextAdmission::Ready <==> !updating && !checkpoint)
}

}
