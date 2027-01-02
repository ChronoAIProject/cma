verus! {

pub open spec fn restart_receipt_variant_rule<R, O>(observed: Result<R, O>, receipt: Option<R>) -> bool {
    &&& (receipt is None <==> observed is Err)
    &&& (receipt matches Some(value) ==> observed == Ok(value))
}

pub open spec fn restart_reconnected_rule(expected: &str, observed: Option<&str>, accepted: bool) -> bool {
    accepted <==> (observed matches Some(conversation) && conversation@ == expected@)
}

pub open spec fn restart_runtime_read_rule<'a, S, O>(
    sandbox: SandboxStatus, flight: Option<&O>, workspace: WorkspaceStatus, worktree: WorktreeStatus,
    cached: Option<&'a S>, step: RuntimeRead<'a, S>,
) -> bool {
    let eligible = sandbox is Active && flight is None && workspace is Ready && worktree is Ready;
    &&& (step is Refuse <==> !eligible)
    &&& (step is Inspect <==> eligible && cached is Some)
    &&& (step matches RuntimeRead::Inspect(status) ==> cached == Some(status))
    &&& (step is Fetch <==> eligible && cached is None)
}

pub open spec fn rollback_runtime_rule(
    expected_boot: &str, generation: u64, revision: u64,
    runtime: Option<(Option<&str>, Option<u64>)>, checkout: u64,
    expected_home: &str, home: Option<Option<&str>>, step: RollbackRuntimeStep,
) -> bool {
    let exact = checkout == revision && (runtime matches Some((Some(boot), Some(observed)))
        && boot@ == expected_boot@ && observed == generation);
    let matched = home matches Some(Some(identity)) && identity@ == expected_home@;
    &&& (step is ReadHome <==> exact && home is None)
    &&& (step is Proceed <==> exact && matched)
    &&& (step is Refuse <==> !exact || home is Some && !matched)
}

pub open spec fn rollback_stop_reply_rule<R, E>(reply: StopReply<R, E>, step: RollbackStopAction<R, E>) -> bool {
    &&& (step is Validate <==> reply is Accepted)
    &&& (step matches RollbackStopAction::Validate(receipt) ==> reply == StopReply::Accepted(receipt))
    &&& (step is Stale <==> reply is StaleFence)
    &&& (step is WarnFailure <==> reply is Failed)
    &&& (step matches RollbackStopAction::WarnFailure(error) ==> reply == StopReply::Failed(error))
    &&& (step is WarnTimeout <==> reply is TimedOut)
    &&& (step is Pending <==> reply is AccessRevoked)
}

pub open spec fn relay_writer_rule(writer: RelayWriter<'_>, pin: RelayPin<'_>, fence: u64, now: i64, valid: bool) -> bool {
    valid <==> writer.kind is RestartAgent && writer.phase is Executing
        && writer.until_ms > now && writer.deadline_ms > now
        && pin.operation@ == writer.operation@ && pin.fence == fence
        && pin.fence == writer.fence && pin.origin == writer.origin
}

#[verifier::prophetic]
pub open spec fn relay_attachment_rule<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    pinned: &'a A, requested: &'a A, equal: F, runtime_matches: bool, workspace: Option<&str>, expected_workspace: &str,
    boot: Option<&str>, generation: Option<u64>, source_boot: &str, source_generation: u64,
    resume: Option<&str>, conversation: &str, valid: bool,
) -> bool {
    valid <==> super::control_helper_rules::comparison_equal((pinned, requested), equal) && runtime_matches
        && (workspace matches Some(workspace) && workspace@ == expected_workspace@)
        && (boot matches Some(boot) && boot@ == source_boot@)
        && generation == Some(source_generation)
        && (resume matches Some(id) && id@ == conversation@)
}

pub open spec fn relay_predecessor_rule(next: u64, step: RelayPredecessor) -> bool {
    &&& (step is Refuse <==> next < 2)
    &&& (step is Original <==> next == 2)
    &&& (step is Numbered <==> next > 2)
    &&& (step matches RelayPredecessor::Numbered(previous) ==> previous as int + 1 == next as int)
}

pub open spec fn relay_text_matches(left: Option<&str>, right: Option<&str>) -> bool {
    left is None && right is None
        || (left matches Some(left) && (right matches Some(right) && left@ == right@))
}

#[verifier::prophetic]
pub open spec fn relay_retained_rule<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    observed: Option<(bool, &'a A, Option<&str>, Option<&str>)>,
    expected: &'a A, equal: F, conversation: Option<&str>, boot: Option<&str>, valid: bool,
) -> bool {
    valid <==> (observed matches Some((confirmed, record, saved_conversation, saved_boot))
        && confirmed && super::control_helper_rules::comparison_equal((record, expected), equal)
        && relay_text_matches(saved_conversation, conversation) && relay_text_matches(saved_boot, boot))
}

}
