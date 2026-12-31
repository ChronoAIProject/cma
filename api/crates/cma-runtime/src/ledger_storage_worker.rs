//! Decide idle reclamation and reserve release from observed worker state.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_storage_worker_spec.rs");

// Rule — The retained store becomes eligible after at least 256 changes since its last attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures worker_reclaim_rule(identity, changes, last, eligible),
))]
pub fn worker_reclaim_due<Identity>(
    identity: Option<Identity>,
    changes: u64,
    last: u64,
) -> Option<Identity> {
    if changes.saturating_sub(last) >= 256 {
        identity
    } else {
        None
    }
}

// Rule — The original storage-hold response requests the reserve release.
#[cfg_attr(verus_keep_ghost, verus_spec(release =>
    ensures worker_reserve_rule(code, release),
))]
pub fn worker_releases_reserve(code: Option<&[u8]>) -> bool {
    match code {
        Some(code) => exact_bytes(code, b"mutation_ledger_storage_hold"),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReserveTarget<Native, Anchored> {
    Native(Native),
    Anchored(Anchored),
}

// Rule — A held directory is the sole reserve target when the worker has one.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures reserve_target_rule(path, anchor, target),
))]
pub fn reserve_target<Native, Anchored>(
    path: Native,
    anchor: Option<Anchored>,
) -> ReserveTarget<Native, Anchored> {
    match anchor {
        Some(directory) => ReserveTarget::Anchored(directory),
        None => ReserveTarget::Native(path),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimPoll<Message> {
    Message(Message),
    Idle,
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimAction<Identity, Message> {
    Dispatch(Message),
    Reclaim(Identity, u64),
    Stop,
}

// Rule — Queued work precedes reclaim. Only an idle live receiver permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures reclaim_poll_rule(poll, identity, changes, action),
))]
pub fn reclaim_poll<Identity, Message>(
    poll: ReclaimPoll<Message>,
    identity: Identity,
    changes: u64,
) -> ReclaimAction<Identity, Message> {
    match poll {
        ReclaimPoll::Message(message) => ReclaimAction::Dispatch(message),
        ReclaimPoll::Idle => ReclaimAction::Reclaim(identity, changes),
        ReclaimPoll::Closed => ReclaimAction::Stop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerSend {
    Sent,
    Full,
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerSendAction {
    Accepted,
    Busy,
    Hold,
}

// Rule — A full queue and a disconnected worker carry distinct refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures worker_send_rule(observed, action),
))]
pub fn worker_send(observed: WorkerSend) -> WorkerSendAction {
    match observed {
        WorkerSend::Sent => WorkerSendAction::Accepted,
        WorkerSend::Full => WorkerSendAction::Busy,
        WorkerSend::Closed => WorkerSendAction::Hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerValidation<Worker, Error> {
    Keep(Worker),
    CloseAndRefuse(Worker, Error),
}

// Rule — A rejected open retains its original error through worker close.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures worker_validation_rule(worker, validation, action),
))]
pub fn worker_validation<Worker, Error>(
    worker: Worker,
    validation: Result<(), Error>,
) -> WorkerValidation<Worker, Error> {
    match validation {
        Ok(()) => WorkerValidation::Keep(worker),
        Err(error) => WorkerValidation::CloseAndRefuse(worker, error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerOpen<Path, Anchor, Vfs> {
    Native(Path, bool, Option<Vfs>),
    Anchored(Anchor),
}

// Rule — An anchored worker opens the held directory. A native worker keeps the original open request.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures worker_open_rule(path, create, vfs, anchor, action),
))]
pub fn worker_open<Path, Anchor, Vfs>(
    path: Path,
    create: bool,
    vfs: Option<Vfs>,
    anchor: Option<Anchor>,
) -> WorkerOpen<Path, Anchor, Vfs> {
    match anchor {
        Some(directory) => WorkerOpen::Anchored(directory),
        None => WorkerOpen::Native(path, create, vfs),
    }
}
