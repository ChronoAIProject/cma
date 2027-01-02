use super::remove_workspace_identity::{removal_number, removal_prefix_matches};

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

pub open spec fn offline_removal_first_message_result<T>(message: Option<(T, FirstMessageDelivery)>, route: OfflineRemovalFirstMessage<T>) -> bool {
    match route {
        OfflineRemovalFirstMessage::Preserve => message is None || (message matches Some((_, delivery)) && (delivery is Completed || delivery is Failed)),
        OfflineRemovalFirstMessage::FailBeforeDispatch(actual) => message == Some((actual, FirstMessageDelivery::Queued)),
        OfflineRemovalFirstMessage::FailAttempted(actual) => message matches Some((original, delivery)) && original == actual
            && !(delivery is Completed || delivery is Failed || delivery is Queued),
    }
}

pub open spec fn offline_removal_worktree_backlink_result(workspace: &str, agent: &str, tree_workspace: &str, backlink: Option<&str>, exact: bool) -> bool {
    exact <==> workspace@ == tree_workspace@ && (backlink matches Some(actual) && actual@ == agent@)
}


pub open spec fn removal_ordinal_digits(suffix: Seq<u8>) -> Seq<u8> {
    if suffix.len() > 0 && suffix[0] == b'+' { suffix.skip(1) } else { suffix }
}

pub open spec fn removal_zero_prefix(digits: Seq<u8>, zeros: int) -> bool {
    &&& 0 <= zeros <= digits.len()
    &&& forall |index: int| 0 <= index < zeros ==> #[trigger] digits[index] == b'0'
    &&& zeros == digits.len() || digits[zeros] != b'0'
}

pub open spec fn removal_worktree_ordinal_result(name: &str, result: Option<u64>) -> bool {
    let raw = vstd::utf8::encode_utf8(name@);
    let prefix = b"wt-"@;
    let digits = removal_ordinal_digits(raw.skip(prefix.len() as int));
    if removal_prefix_matches(raw, prefix) {
        exists |zeros: int| #[trigger] removal_zero_prefix(digits, zeros)
            && result == removal_number(digits.skip(zeros))
    } else {
        result is None
    }
}


pub open spec fn paused_removal_child_action_result(status: AgentStatus, action: Option<MajorOpKind>) -> bool {
    match action {
        None => status is Deleted,
        Some(kind) => kind is DeleteAgent && !(status is Deleted),
    }
}

}
