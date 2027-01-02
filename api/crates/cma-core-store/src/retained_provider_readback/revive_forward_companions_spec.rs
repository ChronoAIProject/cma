verus! {

pub open spec fn forward_revive_command_result<Code, Error>(
    status: AgentStatus,
    at: &str,
    unavailable: Code,
    conflict: Error,
    result: ForwardReviveCommand<'_, Code, Error>,
) -> bool {
    result == match status {
        AgentStatus::Ready => ForwardReviveCommand::Runnable,
        AgentStatus::Failed => ForwardReviveCommand::Failed { code: unavailable, at },
        _ => ForwardReviveCommand::Refused(conflict),
    }
}

#[verifier::prophetic]
pub open spec fn forward_revive_agent_format_one_answer<Format, Error, Read>(
    status: AgentStatus,
    attachment_present: bool,
    read_format: Read,
) -> bool
where
    Read: FnOnce() -> Result<Option<Format>, Error>,
{
    (status is Ready) == attachment_present ==> {
        &&& read_format.requires(())
        &&& (exists|answer: Result<Option<Format>, Error>| #[trigger] read_format.ensures((), answer))
        &&& (forall|left: Result<Option<Format>, Error>, right: Result<Option<Format>, Error>|
            #[trigger] read_format.ensures((), left) && #[trigger] read_format.ensures((), right)
                ==> left == right)
    }
}

#[verifier::prophetic]
pub open spec fn forward_revive_agent_writer_result<Format, Error, Read>(
    status: AgentStatus,
    attachment_present: bool,
    read_format: Read,
    conflict: Error,
    result: Result<ForwardReviveAgentWriter, Error>,
) -> bool
where
    Read: FnOnce() -> Result<Option<Format>, Error>,
{
    if (status is Ready) == attachment_present {
        exists |observed: Result<Option<Format>, Error>| #[trigger] read_format.ensures((), observed)
            && result == match observed {
                Ok(Some(_)) => Ok(ForwardReviveAgentWriter::Segmented),
                Ok(None) => Ok(ForwardReviveAgentWriter::Legacy),
                Err(error) => Err(error),
            }
    } else {
        result == Err(conflict)
    }
}

pub open spec fn forward_revive_owner_closure_result<Slots, Predecessor, Proof>(
    published: Confirmed<()>,
    slots: Option<Slots>,
    predecessor: Option<Predecessor>,
    pause_proof: Option<Proof>,
    result: ForwardReviveOwnerClosure<Slots, Predecessor, Proof>,
) -> bool {
    result == if published is Applied {
        match (slots, predecessor, pause_proof) {
            (Some(slots), Some(predecessor), Some(pause_proof)) =>
                ForwardReviveOwnerClosure::WithClosure { slots, predecessor, pause_proof },
            _ => ForwardReviveOwnerClosure::WithoutClosure,
        }
    } else {
        ForwardReviveOwnerClosure::Return(published)
    }
}

pub open spec fn forward_revive_post_write_result<C, L, T, E>(
    credential: Option<C>,
    legacy: Vec<L>,
    tombstones: T,
    events: Vec<E>,
    plan: Seq<ForwardReviveCompanion<C, L, T, E>>,
) -> bool {
    let obligatory = seq![
        ForwardReviveCompanion::PublishLegacy(legacy),
        ForwardReviveCompanion::ClearTombstones(tombstones),
        ForwardReviveCompanion::SettleCommands,
        ForwardReviveCompanion::RecordUsage,
        ForwardReviveCompanion::AppendEvents(events),
    ];
    plan =~= match credential {
        Some(authority) => seq![ForwardReviveCompanion::VerifyCredential(authority)] + obligatory,
        None => obligatory,
    }
}


pub open spec fn forward_revive_read_result<T>(
    observation: ForwardReviveRead<T>,
    next: ForwardReviveReadNext<T>,
) -> bool {
    match observation {
        ForwardReviveRead::Phase(Some(row)) => next == ForwardReviveReadNext::Current(row),
        ForwardReviveRead::Phase(None) => next == ForwardReviveReadNext::CheckFence,
        ForwardReviveRead::MissFence(ForwardReviveFence::Current) =>
            next == ForwardReviveReadNext::ReadReplay,
        ForwardReviveRead::MissFence(ForwardReviveFence::Stale) =>
            next == ForwardReviveReadNext::Return(Confirmed::StaleFence),
        ForwardReviveRead::MissFence(ForwardReviveFence::Superseded) =>
            next == ForwardReviveReadNext::Return(Confirmed::Superseded),
        ForwardReviveRead::Replay(matches) =>
            next == ForwardReviveReadNext::Return(if matches { Confirmed::Replayed(()) } else { Confirmed::Superseded }),
    }
}

}
