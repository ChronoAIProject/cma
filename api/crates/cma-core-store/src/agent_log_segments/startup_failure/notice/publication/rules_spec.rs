verus! {

/// The stored notice names this Open and a revision that the Agent has reached.
pub open spec fn notice_of_open(notice: &StoredNotice<'_>, origin: u64, payload: &str, revision: i64, prior: i64, reached: u64) -> bool {
    &&& notice.origin matches Some(stored) && stored as int == origin as int
    &&& notice.payload matches Some(stored) && stored@ == payload@
    &&& revision as int == prior + 1 && 0 <= revision as int <= reached as int
}

pub open spec fn startup_notice_replay_rule(
    notice: Option<&StoredNotice<'_>>, operation: &str, origin: u64, payload: &str, reached: u64, replay: NoticeReplay,
) -> bool {
    match notice {
        None => replay is New,
        Some(notice) => match notice.operation {
            None => replay == NoticeReplay::Unreadable(NoticeField::Operation),
            Some(stored) if stored@ != operation@ => replay is New,
            _ => if origin > i64::MAX {
                replay == NoticeReplay::TooLarge(NoticeNumber::Origin(origin))
            } else {
                match (notice.revision, notice.prior) {
                    (None, _) => replay == NoticeReplay::Unreadable(NoticeField::Revision),
                    (_, None) => replay == NoticeReplay::Unreadable(NoticeField::Prior),
                    (Some(revision), Some(prior)) => {
                        &&& replay is Replay <==> notice_of_open(notice, origin, payload, revision, prior, reached)
                        &&& replay is Replay || replay is Conflict
                    },
                }
            },
        },
    }
}

pub open spec fn startup_replay_step_rule(required: bool, recorded: Option<bool>, step: ReplayStep) -> bool {
    &&& step is ReadLog <==> required && recorded is None
    &&& step is Replayed <==> required && recorded == Some(true)
}

#[verifier::prophetic]
pub open spec fn startup_notice_workspace_rule<F: FnOnce() -> bool>(held: u64, claimed: u64, same_otherwise: F, follows: bool) -> bool {
    if held < claimed { !follows } else { same_otherwise.ensures((), follows) }
}

pub open spec fn startup_agent_since_rule(same: bool, claimed: u64, stored: u64, since: AgentSince) -> bool {
    &&& since is Claimed <==> same
    &&& since is Later <==> !same && claimed < stored
}

pub open spec fn startup_new_message_rule<M>(claimed: Option<&M>, stored: Option<&M>, new: Option<&M>) -> bool {
    new == if claimed is None { stored } else { None }
}

pub open spec fn startup_message_waits_rule(message: NewMessage, waits: bool) -> bool {
    waits == {
        &&& !message.claimed_command && !message.claimed_hold
        &&& message.bound && message.pending
        &&& message.queued && message.attempt == 0 && message.recovery == 0
    }
}

pub open spec fn startup_notice_head_rule(position: u64, notice: Option<Option<i64>>, expected: Result<u64, NumbersRefusal>) -> bool {
    match notice {
        None => expected == Ok::<u64, NumbersRefusal>(position),
        Some(head) => if position == u64::MAX {
            expected == Err::<u64, _>(NumbersRefusal::LastPosition)
        } else if position >= i64::MAX {
            expected == Err::<u64, _>(NumbersRefusal::TooLarge(NoticeNumber::Position((position + 1) as u64)))
        } else {
            let named = head matches Some(head) && head as int == position + 1;
            expected == Ok::<u64, NumbersRefusal>(if named { (position + 1) as u64 } else { position })
        },
    }
}

#[verifier::prophetic]
pub open spec fn startup_notice_end_rule<E, F: FnOnce(&E) -> bool>(
    written: Result<Confirmed<()>, E>, transient: F, end: NoticeEnd<E>,
) -> bool {
    match written {
        Ok(confirmed) => if confirmed is Applied || confirmed is Replayed {
            end == NoticeEnd::<E>::Commit(confirmed)
        } else {
            end == NoticeEnd::<E>::Abort(Ok(confirmed))
        },
        Err(error) => {
            ||| end is Again && transient.ensures((&error,), true)
            ||| end == NoticeEnd::<E>::Abort(Err(error)) && transient.ensures((&error,), false)
        },
    }
}

#[verifier::prophetic]
pub open spec fn startup_notice_answer_rule<F: FnOnce() -> bool>(
    committed: bool, confirmed: Confirmed<()>, current: F, answer: Option<Confirmed<()>>,
) -> bool {
    match answer {
        None => !committed,
        Some(answer) => committed && ((answer == confirmed && current.ensures((), true))
            || (answer is Superseded && current.ensures((), false))),
    }
}

}
