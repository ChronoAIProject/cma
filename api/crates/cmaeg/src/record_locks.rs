//! Order local writes to the same record while bounding concurrent store work.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, Semaphore, SemaphorePermit};

const MAX_ACTIVE: usize = 64;

pub(crate) struct RecordLocks {
    entries: Mutex<HashMap<Arc<str>, Arc<AsyncMutex<()>>>>,
    capacity: Semaphore,
}

impl Default for RecordLocks {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            capacity: Semaphore::new(MAX_ACTIVE),
        }
    }
}

impl RecordLocks {
    pub(crate) async fn lock(&self, record: &str) -> RecordGuard<'_> {
        let record = Arc::<str>::from(record);
        let mutex = {
            let mut entries = self.entries.lock().unwrap();
            entries.entry(record.clone()).or_default().clone()
        };
        let entry = Entry {
            locks: self,
            record,
            mutex,
        };
        // A waiter for the same record must not occupy a store slot.
        let guard = entry.mutex.clone().lock_owned().await;
        let capacity = self
            .capacity
            .acquire()
            .await
            .expect("record locks stay open");
        RecordGuard {
            _capacity: capacity,
            _guard: guard,
            _entry: entry,
        }
    }
}

pub(crate) struct RecordGuard<'a> {
    _capacity: SemaphorePermit<'a>,
    _guard: OwnedMutexGuard<()>,
    // Dropped after the guard releases its reference.
    _entry: Entry<'a>,
}

struct Entry<'a> {
    locks: &'a RecordLocks,
    record: Arc<str>,
    mutex: Arc<AsyncMutex<()>>,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        let mut entries = self.locks.entries.lock().unwrap();
        // The map and this entry are the final references. A queued or newly
        // arriving writer holds its own reference under the same map lock.
        if Arc::strong_count(&self.mutex) == 2 {
            entries.remove(&self.record);
        }
    }
}

#[cfg(test)]
#[path = "record_locks_tests.rs"]
mod tests;
