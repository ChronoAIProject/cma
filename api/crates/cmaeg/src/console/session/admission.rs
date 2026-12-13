//! Bound both active work and waiting callers. Only a distinct key may wait
//! behind a full semaphore. A key schedules work and carries no authority.
use std::sync::{Mutex, MutexGuard};

use tokio::{
    sync::{Semaphore, SemaphorePermit},
    time::{timeout_at, Instant},
};

use super::StoreError;

pub(super) struct Admission {
    active: Semaphore,
    limit: usize,
    keys: Mutex<Vec<Option<[u8; 32]>>>,
}

pub(crate) struct Permit<'a> {
    admission: &'a Admission,
    key: Option<[u8; 32]>,
    active: Option<SemaphorePermit<'a>>,
    pub(super) waited: bool,
}

impl Admission {
    pub(super) fn new(active: usize, waiting: usize) -> Self {
        Self {
            active: Semaphore::new(active),
            limit: active + waiting,
            keys: Mutex::new(Vec::new()),
        }
    }

    fn keys(&self) -> MutexGuard<'_, Vec<Option<[u8; 32]>>> {
        self.keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) async fn acquire(
        &self,
        key: Option<[u8; 32]>,
        deadline: Instant,
    ) -> Result<Permit<'_>, StoreError> {
        let active = {
            let mut keys = self.keys();
            let active = self.active.try_acquire().ok();
            if keys.len() >= self.limit
                || (active.is_none() && (key.is_none() || keys.contains(&key)))
            {
                return Err(StoreError::Unavailable);
            }
            keys.push(key);
            active
        };
        let mut permit = Permit {
            admission: self,
            key,
            waited: active.is_none(),
            active,
        };
        if permit.waited {
            permit.active = Some(
                timeout_at(deadline, self.active.acquire())
                    .await
                    .map_err(|_| StoreError::Unavailable)?
                    .map_err(|_| StoreError::Unavailable)?,
            );
        }
        Ok(permit)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut keys = self.admission.keys();
        if let Some(index) = keys.iter().position(|key| key == &self.key) {
            keys.swap_remove(index);
        }
        drop(self.active.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn overflow_requires_a_distinct_key_and_releases_abandoned_waiters() {
        let gate = Admission::new(1, 1);
        let deadline = Instant::now() + Duration::from_secs(3);
        let holder = gate.acquire(Some([1; 32]), deadline).await.unwrap();
        assert!(gate.acquire(None, deadline).await.is_err());
        assert!(gate.acquire(Some([1; 32]), deadline).await.is_err());
        let mut cancelled = Box::pin(gate.acquire(Some([2; 32]), deadline));
        assert!(futures_util::poll!(&mut cancelled).is_pending());
        assert!(gate.acquire(Some([3; 32]), deadline).await.is_err());
        drop(cancelled);
        let mut timed = Box::pin(gate.acquire(Some([2; 32]), deadline));
        assert!(futures_util::poll!(&mut timed).is_pending());
        tokio::time::advance(Duration::from_secs(3)).await;
        assert!(timed.await.is_err());
        let mut survivor =
            Box::pin(gate.acquire(Some([2; 32]), Instant::now() + Duration::from_secs(3)));
        assert!(futures_util::poll!(&mut survivor).is_pending());
        drop(holder);
        assert!(survivor.await.unwrap().waited);
    }
}
