//! Bounded SQLite ownership. The worker owns the connection and lifetime lock.
//! No database error or path is exposed through operational diagnostics.
pub(crate) mod anchored;
mod connection;
mod diagnostics;
mod inspection;
pub(crate) use inspection::{inspect_closed, inspect_retained, ClosedInspection};
#[cfg(test)]
pub(crate) mod fault_vfs;
mod paths;
mod probe;
pub(crate) mod reserve;
#[cfg(test)]
mod reserve_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender, TryRecvError, TrySendError};

use cma_runtime::ledger_selection::guard_inode_set_matches;
use cma_runtime::ledger_storage_worker::{
    reclaim_poll, reserve_target, worker_open, worker_reclaim_due, worker_releases_reserve,
    worker_send, worker_validation, ReclaimAction, ReclaimPoll, ReserveTarget, WorkerOpen,
    WorkerSend, WorkerSendAction, WorkerValidation,
};

use crate::failure::{Result, RuntimeError};
use rusqlite::Connection;
use tokio::sync::oneshot;

pub(crate) use connection::reclaim_incremental;
pub(crate) use probe::run as probe;

// formal: no decision — Map the existing incremental observation to the original storage refusal.
pub(crate) fn require_incremental(database: &Connection) -> Result<()> {
    if !connection::is_incremental(database)? {
        return Err(invalid());
    }
    Ok(())
}

// formal: core — Copy the retained file, sync it and mirror exhausted reserve before syncing the stage. | ledger_inspection_rules::copy_releases_reserve
pub(crate) fn stage_retained_copy(
    source: &Path,
    destination: &Path,
    proof: &ClosedInspection,
) -> Result<()> {
    let _writer = paths::prepare(destination, true)?;
    let path = destination.join("ledger.sqlite3");
    let mut staged = paths::open_file(&path, false)?;
    proof.copy_at(source, &mut staged)?;
    staged.sync_all().map_err(|error| {
        diagnostics::io(
            "storage.stage.database_sync",
            "stage_retained_copy",
            "database",
            &error,
            storage_error,
        )
    })?;
    if cma_runtime::ledger_inspection_rules::copy_releases_reserve(reserve::remaining(source)?) {
        reserve::release(destination)?;
    }
    crate::fs_durability::sync_directory(destination).map_err(|error| {
        diagnostics::io(
            "storage.stage.directory_sync",
            "stage_retained_copy",
            "store_directory",
            &error,
            storage_error,
        )
    })
}

const QUEUE_LIMIT: usize = 8;
pub(crate) use cma_runtime::ledger_connection_rules::MAX_CONNECTION_VALUE_BYTES as MAX_VALUE_BYTES;

type Work = Box<dyn FnOnce(&mut Connection) + Send>;
enum Message {
    Work(Work),
    Close(oneshot::Sender<Result<()>>),
}

// Field order closes SQLite before unregistering its descriptor VFS even if a
// work callback panics. Close acknowledgement follows destruction of all locks.
struct WorkerConnection {
    database: Option<Connection>,
    _vfs: Option<anchored::Vfs>,
    _lock: std::fs::File,
    _outer: Option<std::sync::Arc<std::fs::File>>,
}
impl WorkerConnection {
    // formal: no decision — Close the sole connection and drop the held worker resources.
    fn close(mut self) -> Result<()> {
        self.database
            .take()
            .ok_or_else(storage_error)?
            .close()
            .map_err(|_| storage_error())
    }
}

pub(crate) struct Storage {
    sender: SyncSender<Message>,
    path: PathBuf,
    anchor: Option<std::sync::Arc<std::fs::File>>,
}

impl Storage {
    // formal: no decision — Open the original path in the supplied mode and return the worker result.
    pub(crate) async fn open(path: PathBuf, create: bool, pages: u32) -> Result<Self> {
        Self::open_named(path, create, pages, None, None, None).await
    }

    #[cfg(test)]
    pub(crate) async fn open_fault_vfs(
        path: PathBuf,
        create: bool,
        pages: u32,
        name: String,
    ) -> Result<Self> {
        Self::open_named(path, create, pages, Some(name), None, None).await
    }

    // formal: no decision — Open with the supplied lock and validate the existing incremental format.
    pub(crate) async fn open_with_lock(
        path: PathBuf,
        pages: u32,
        lock: std::sync::Arc<std::fs::File>,
    ) -> Result<Self> {
        Self::open_named(path, false, pages, None, Some(lock), None)
            .await?
            .validate(|database| require_incremental(database))
            .await
    }

    // formal: no decision — Open the supplied held directory and return the worker result.
    pub(crate) async fn open_anchored(
        directory: std::sync::Arc<std::fs::File>,
        pages: u32,
    ) -> Result<Self> {
        Self::open_named(PathBuf::new(), true, pages, None, None, Some(directory)).await
    }

    // formal: core — Apply the checked idle reclamation and preserve queued work before each idle attempt. | ledger_storage_worker::reclaim_poll
    async fn open_named(
        path: PathBuf,
        create: bool,
        pages: u32,
        vfs: Option<String>,
        outer_lock: Option<std::sync::Arc<std::fs::File>>,
        anchor: Option<std::sync::Arc<std::fs::File>>,
    ) -> Result<Self> {
        let (sender, receiver) = sync_channel(QUEUE_LIMIT);
        let (opened, ready) = oneshot::channel();
        let directory = path.clone();
        let retained_anchor = anchor.clone();
        let schedule_reclamation = outer_lock.is_some();
        std::thread::Builder::new()
            .name("runtime-ledger".into())
            .spawn(move || {
                let outer_lock = outer_lock;
                let opened_connection = match worker_open(&path, create, vfs.as_deref(), anchor) {
                    WorkerOpen::Anchored(directory) => anchored::open(directory, pages)
                        .map(|(db, lock, vfs)| (db, lock, Some(vfs))),
                    WorkerOpen::Native(path, create, vfs) => {
                        connection::open(path, create, pages, vfs)
                            .map(|(db, lock)| (db, lock, None))
                    }
                };
                let opened_connection = opened_connection.and_then(|(database, lock, vfs)| {
                    let identity = schedule_reclamation
                        .then(|| inspection::identities(&path))
                        .transpose()?;
                    Ok((database, lock, vfs, identity))
                });
                let (database, lock, anchored_vfs, store_identity) = match opened_connection {
                    Ok(opened) => opened,
                    Err(error) => {
                        if opened.send(Err(error)).is_err() {
                            tracing::error!(
                                phase = "open_reply",
                                "ledger caller disconnected during open refusal"
                            );
                        }
                        return;
                    }
                };
                let mut connection = WorkerConnection {
                    database: Some(database),
                    _vfs: anchored_vfs,
                    _lock: lock,
                    _outer: outer_lock,
                };
                if opened.send(Ok(())).is_err() {
                    return;
                }
                let mut last_reclamation = 0;
                loop {
                    let database = connection
                        .database
                        .as_mut()
                        .expect("worker owns its connection");
                    let changes = database.total_changes();
                    let message = if let Some(identity) =
                        worker_reclaim_due(store_identity, changes, last_reclamation)
                    {
                        let observed = match receiver.try_recv() {
                            Ok(message) => ReclaimPoll::Message(message),
                            Err(TryRecvError::Empty) => ReclaimPoll::Idle,
                            Err(TryRecvError::Disconnected) => ReclaimPoll::Closed,
                        };
                        match reclaim_poll(observed, identity, changes) {
                            ReclaimAction::Dispatch(message) => message,
                            ReclaimAction::Reclaim(identity, changes) => {
                                last_reclamation = changes;
                                reclaim_idle(database, &path, identity);
                                match receiver.recv() {
                                    Ok(message) => message,
                                    Err(_) => break,
                                }
                            }
                            ReclaimAction::Stop => break,
                        }
                    } else {
                        match receiver.recv() {
                            Ok(message) => message,
                            Err(_) => break,
                        }
                    };
                    match message {
                        Message::Work(work) => work(database),
                        Message::Close(reply) => {
                            let result = connection.close();
                            let _ = reply.send(result);
                            return;
                        }
                    }
                }
                drop(connection);
            })
            .map_err(|_| storage_error())?;
        ready.await.map_err(|_| storage_error())??;
        Ok(Self {
            sender,
            path: directory,
            anchor: retained_anchor,
        })
    }

    // formal: core — An admitted transaction sends its original result and releases reserve only for the checked storage hold. | ledger_storage_worker::worker_releases_reserve
    pub(crate) async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, result) = oneshot::channel();
        let directory = self.path.clone();
        let anchor = self.anchor.clone();
        self.send(Message::Work(Box::new(move |connection| {
            // Finish an admitted transaction even if its caller disconnects.
            // A cancelled wait never implies that the transaction did not commit.
            let outcome = work(connection);
            let code = outcome.as_ref().err().map(|error| error.code.as_bytes());
            if worker_releases_reserve(code) {
                // Do not retry the transaction or effect after an ambiguous error.
                // Free physical headroom for a subsequent durable-state inspection.
                // The zero-length reserve persists the new-admission hold on restart.
                release_reserve(&directory, anchor.as_deref());
            }
            let _ = reply.send(outcome);
        })))?;
        result.await.map_err(|_| storage_error())?
    }

    // formal: no decision — Submit the close request and return the worker’s original close reply.
    pub(crate) async fn close(self) -> Result<()> {
        let (reply, result) = oneshot::channel();
        self.send(Message::Close(reply))?;
        result.await.map_err(|_| storage_error())?
    }

    /// A rejected open must release its writer before the refusal is observable.
    /// Dropping only the sender lets a subsequent open race worker shutdown.
    // formal: core — Close a rejected worker before returning the unchanged validation error. | ledger_storage_worker::worker_validation
    pub(crate) async fn validate(
        self,
        work: impl FnOnce(&mut Connection) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let validation = self.call(work).await;
        match worker_validation(self, validation) {
            WorkerValidation::Keep(worker) => Ok(worker),
            WorkerValidation::CloseAndRefuse(worker, original) => {
                if let Err(close) = worker.close().await {
                    tracing::error!(code = %close.code, "ledger close failed after open validation refusal");
                }
                Err(original)
            }
        }
    }

    // formal: core — Map the observed channel disposition to its exact worker response. | ledger_storage_worker::worker_send
    fn send(&self, message: Message) -> Result<()> {
        let observed = match self.sender.try_send(message) {
            Ok(()) => WorkerSend::Sent,
            Err(TrySendError::Full(_)) => WorkerSend::Full,
            Err(TrySendError::Disconnected(_)) => WorkerSend::Closed,
        };
        match worker_send(observed) {
            WorkerSendAction::Accepted => Ok(()),
            WorkerSendAction::Busy => Err(RuntimeError::rejected(
                "mutation_ledger_busy",
                "runtime mutation ledger worker capacity is exhausted",
            )),
            WorkerSendAction::Hold => Err(storage_error()),
        }
    }
}

// formal: core — Match the original store inodes before reclaim and before a reserve release after an error. | ledger_selection::guard_inode_set_matches
fn reclaim_idle(database: &Connection, path: &Path, identity: [(u64, u64); 3]) {
    if !inspection::identities(path).is_ok_and(|actual| guard_inode_set_matches(actual, identity)) {
        tracing::error!(
            phase = "reclaim_store_identity",
            "runtime mutation ledger directory changed"
        );
        return;
    }
    let result = connection::is_incremental(database).and_then(|enabled| {
        if enabled {
            reclaim_incremental(database)
        } else {
            Ok(0)
        }
    });
    match result {
        Ok(0) => {}
        Ok(pages) => tracing::debug!(pages, "reclaimed runtime mutation ledger pages"),
        Err(error) => {
            tracing::error!(code = %error.code, "runtime mutation ledger incremental vacuum failed");
            if inspection::identities(path)
                .is_ok_and(|actual| guard_inode_set_matches(actual, identity))
            {
                release_reserve(path, None);
            }
        }
    }
}

// formal: core — Release the reserve only through the selected held directory or original path. | ledger_storage_worker::reserve_target
fn release_reserve(path: &Path, anchor: Option<&std::fs::File>) {
    let released = match reserve_target(path, anchor) {
        ReserveTarget::Anchored(directory) => anchored::release(directory),
        ReserveTarget::Native(path) => reserve::release(path),
    };
    if let Err(error) = released {
        tracing::error!(code = %error.code, phase = "release_reserve", "ledger cleanup failed");
    }
}

// formal: no decision — Construct the original storage hold response.
fn storage_error() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification",
    )
}

// formal: no decision — Construct the original invalid storage response.
fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_storage_invalid",
        "runtime mutation ledger storage contract is invalid",
    )
}
