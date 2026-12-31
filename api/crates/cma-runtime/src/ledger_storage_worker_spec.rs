use crate::enforcement::same_bytes;

verus! {

pub open spec fn worker_reclaim_rule<Identity>(
    identity: Option<Identity>, changes: u64, last: u64, eligible: Option<Identity>,
) -> bool {
    &&& (eligible.is_some() <==> identity.is_some() && changes as int >= last as int + 256)
    &&& (eligible.is_some() ==> eligible == identity)
}

pub open spec fn worker_reserve_rule(code: Option<&[u8]>, release: bool) -> bool {
    release <==> (code.is_some() && same_bytes(code.unwrap()@, b"mutation_ledger_storage_hold"@))
}

pub open spec fn reserve_target_rule<Native, Anchored>(
    path: Native, anchor: Option<Anchored>, target: ReserveTarget<Native, Anchored>,
) -> bool {
    &&& (target is Anchored <==> anchor.is_some())
    &&& (target is Anchored ==> target == ReserveTarget::Anchored(anchor.unwrap()))
    &&& (target is Native ==> target == ReserveTarget::Native(path))
}

pub open spec fn reclaim_poll_rule<Identity, Message>(
    poll: ReclaimPoll<Message>, identity: Identity, changes: u64,
    action: ReclaimAction<Identity, Message>,
) -> bool {
    &&& (action is Dispatch <==> poll is Message)
    &&& (action is Reclaim <==> poll is Idle)
    &&& (action is Stop <==> poll is Closed)
    &&& (action is Reclaim ==> action == ReclaimAction::Reclaim(identity, changes))
    &&& match (poll, action) {
        (ReclaimPoll::Message(observed), ReclaimAction::Dispatch(offered)) => observed == offered,
        _ => true,
    }
}

pub open spec fn worker_send_rule(observed: WorkerSend, action: WorkerSendAction) -> bool {
    &&& (action is Accepted <==> observed is Sent)
    &&& (action is Busy <==> observed is Full)
    &&& (action is Hold <==> observed is Closed)
}

pub open spec fn worker_validation_rule<Worker, Error>(
    worker: Worker, validation: Result<(), Error>, action: WorkerValidation<Worker, Error>,
) -> bool {
    &&& (action is Keep <==> validation.is_ok())
    &&& (action is Keep ==> action == WorkerValidation::Keep(worker))
    &&& (action is CloseAndRefuse ==>
        action == WorkerValidation::CloseAndRefuse(worker, validation.unwrap_err()))
}

pub open spec fn worker_open_rule<Path, Anchor, Vfs>(
    path: Path, create: bool, vfs: Option<Vfs>, anchor: Option<Anchor>,
    action: WorkerOpen<Path, Anchor, Vfs>,
) -> bool {
    &&& (action is Anchored <==> anchor.is_some())
    &&& (action is Anchored ==> action == WorkerOpen::Anchored(anchor.unwrap()))
    &&& (action is Native ==> action == WorkerOpen::Native(path, create, vfs))
}

}
