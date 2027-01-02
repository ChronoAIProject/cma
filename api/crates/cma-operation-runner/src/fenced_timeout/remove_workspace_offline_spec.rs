verus! {

pub open spec fn removal_segment_character(scalar: char) -> bool {
    scalar != '/' && 31 < scalar as int && !(127 <= scalar as int <= 159)
}

pub open spec fn removal_segment_prefix(value: Seq<char>, rest: Seq<char>) -> bool {
    let read = value.len() - rest.len();
    &&& 0 <= read <= value.len()
    &&& rest =~= value.skip(read)
    &&& forall |i: int| 0 <= i < read ==> removal_segment_character(#[trigger] value[i])
}

pub open spec fn removal_directory_segment_result(value: &str, result: bool) -> bool {
    result <==> value@.len() != 0 && value@ != "."@ && value@ != ".."@
        && forall |i: int| 0 <= i < value@.len() ==> removal_segment_character(#[trigger] value@[i])
}

pub open spec fn removal_directory_root_result(home: &str, name: &str, name_valid: bool, observed: &str, result: bool) -> bool {
    result <==> name_valid && observed@ == home@ + name@
}

pub open spec fn removal_directory_worktree_result(root: &str, name: &str, ordinal: Option<u64>, observed: &str, result: bool) -> bool {
    result <==> (ordinal matches Some(number) && number > 0)
        && observed@ == root@ + "/.worktrees/"@ + name@
}

pub open spec fn removal_home_identity_result<I,E>(observed: Option<Result<I,E>>, result: Result<I,RemovalHomeError<E>>) -> bool {
    match result {
        Ok(identity) => observed == Some(Ok(identity)),
        Err(RemovalHomeError::NotReady) => observed is None,
        Err(RemovalHomeError::Corrupt(error)) => observed == Some(Err(error)),
    }
}

pub open spec fn offline_removal_child_entry_result(status: AgentStatus, selected: Option<MajorOpKind>, accepted: bool) -> bool {
    accepted <==> status is Deleting || selected == Some(MajorOpKind::DeleteAgent)
}

pub open spec fn offline_removal_stop_reason_result<R>(status: AgentStatus, lease: Option<LeaseObservation<'_>>, reason: Option<R>, result: Result<Option<R>, ()>) -> bool {
    let stopping = status is Stopping;
    let held = lease matches Some(claim) && claim.kind is StopAgent && claim.phase is Executing && claim.fence > 0;
    (!stopping ==> result == Ok(None))
        && (stopping && held && reason.is_some() ==> result == Ok(reason))
        && (stopping && (!held || reason.is_none()) ==> result is Err)
}

pub open spec fn offline_removal_child_pause_result(status: AgentStatus, pause: bool) -> bool {
    pause <==> status is Ready || status is Working || status is WaitingApproval
}

pub open spec fn offline_removal_delete_lease_result(status: AgentStatus, lease: Option<LeaseObservation<'_>>, accepted: bool) -> bool {
    accepted <==> status is Deleting && (lease matches Some(claim)
        && claim.kind is DeleteAgent && claim.phase is Executing && claim.fence > 0)
}

pub open spec fn offline_removal_history_tail_result(tail: Option<u64>, sequence: u64, matches: bool) -> bool {
    matches <==> tail == Some(sequence) || (tail is None && sequence == 0)
}

pub open spec fn offline_removal_first_message_result<T>(message: Option<(T, bool, bool)>, route: OfflineRemovalFirstMessage<T>) -> bool {
    match route {
        OfflineRemovalFirstMessage::Preserve => message is None || (message matches Some((_, terminal, _)) && terminal),
        OfflineRemovalFirstMessage::FailBeforeDispatch(actual) => message matches Some((original, terminal, queued)) && !terminal && queued && original == actual,
        OfflineRemovalFirstMessage::FailAttempted(actual) => message matches Some((original, terminal, queued)) && !terminal && !queued && original == actual,
    }
}

pub open spec fn offline_removal_worktree_backlink_result(workspace: &str, agent: &str, tree_workspace: &str, backlink: Option<&str>, exact: bool) -> bool {
    exact <==> workspace@ == tree_workspace@ && (backlink matches Some(actual) && actual@ == agent@)
}

}
