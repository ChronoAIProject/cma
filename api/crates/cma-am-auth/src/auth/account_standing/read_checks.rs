//! Only read-only HTTP requests present before dispatch can share a standing read.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::future::{BoxFuture, FutureExt, WeakShared};
use tokio::{
    sync::Semaphore,
    time::{timeout_at, Instant},
};

use super::{
    AccountDeletionError, AccountStanding, SubjectId, MAX_POINT_READS, MAX_POINT_WAITERS,
    POINT_READ_BUDGET,
};

type Check = BoxFuture<'static, Result<bool, AccountDeletionError>>;
const CAPACITY: usize = MAX_POINT_READS + MAX_POINT_WAITERS;
// Give sibling GETs released by the same credential verification one timer
// tick to register. This time is charged to each caller's read budget.
const REGISTRATION: Duration = Duration::from_millis(1);

pub(in crate::auth) struct ReadChecks {
    pending: Arc<Mutex<HashMap<SubjectId, WeakShared<Check>>>>,
    callers: Semaphore,
}

impl Default for ReadChecks {
    fn default() -> Self {
        Self {
            pending: Default::default(),
            callers: Semaphore::new(CAPACITY),
        }
    }
}

impl ReadChecks {
    pub(super) async fn check(
        &self,
        source: &Arc<dyn AccountStanding>,
        subject: &SubjectId,
    ) -> Result<bool, AccountDeletionError> {
        let started = Instant::now();
        let deadline = started + POINT_READ_BUDGET;
        if source.cached_denial(subject) {
            return Ok(true);
        }
        let _caller = self
            .callers
            .try_acquire()
            .map_err(|_| AccountDeletionError::Unavailable)?;
        let check = {
            let mut pending = self.pending.lock().expect("pending standing reads");
            if let Some(read) = pending.get(subject).and_then(WeakShared::upgrade) {
                read
            } else {
                // Weak handles never keep cancelled work alive.
                if pending.len() >= CAPACITY {
                    pending.retain(|_, read| read.upgrade().is_some());
                }
                let registry = self.pending.clone();
                let id = subject.clone();
                let standing = source.clone();
                let read = async move {
                    tokio::time::sleep_until(started + REGISTRATION).await;
                    // Seal before I/O. A later request may follow a durable
                    // deletion on another replica and must get a new read.
                    registry.lock().expect("pending standing reads").remove(&id);
                    if Instant::now() >= deadline {
                        return Err(AccountDeletionError::Unavailable);
                    }
                    standing.erasing(&id).await
                }
                .boxed()
                .shared();
                pending.insert(
                    subject.clone(),
                    read.downgrade().expect("new standing read"),
                );
                read
            }
        };
        let result = timeout_at(deadline, check).await;
        if source.cached_denial(subject) {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Err(AccountDeletionError::Unavailable);
        }
        result.map_err(|_| AccountDeletionError::Unavailable)?
    }
}
