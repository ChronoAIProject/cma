//! Bounded scheduling for lazy preparation. Durable proof remains the authority.
use super::*;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub(in crate::store) mod telemetry;
#[cfg(test)]
mod tests;

const PREPARATION_DEADLINE: Duration = Duration::from_secs(10);
const FAILURE_COOLDOWN: Duration = Duration::from_secs(60);
const SUCCESS_COOLDOWN: Duration = Duration::from_secs(30 * 60);
const MAX_CACHED_AGENTS: usize = 1_024;

pub(in crate::store) struct Preparation {
    slots: Semaphore,
    cooldowns: Mutex<BTreeMap<AgentId, Instant>>,
}

impl Default for Preparation {
    fn default() -> Self {
        Self {
            slots: Semaphore::new(1),
            cooldowns: Mutex::new(BTreeMap::new()),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::store) enum TestLogMode {
    #[default]
    Lazy,
    PreparedFixture,
    Legacy,
}

#[derive(Clone, Copy)]
enum Prepared {
    Reused,
    Audited,
}

impl Preparation {
    async fn prepare<F>(&self, id: &AgentId, operation: F)
    where
        F: std::future::Future<Output = Result<Prepared, ()>>,
    {
        let now = Instant::now();
        // Cache only scheduling. Neither a positive nor a negative entry grants
        // trust: the caller still validates the fresh durable snapshot.
        if self
            .cooldowns
            .lock()
            .expect("fleet scheduling poisoned")
            .get(id)
            .is_some_and(|until| *until > now)
        {
            return;
        }
        let Ok(_permit) = self.slots.try_acquire() else {
            telemetry::record(telemetry::Event::Busy);
            return;
        };
        if self
            .cooldowns
            .lock()
            .expect("fleet scheduling poisoned")
            .get(id)
            .is_some_and(|until| *until > Instant::now())
        {
            return;
        }
        self.remember(id, now + FAILURE_COOLDOWN);
        let outcome = tokio::time::timeout(PREPARATION_DEADLINE, operation).await;
        match outcome {
            Ok(Ok(prepared)) => {
                self.remember(id, Instant::now() + SUCCESS_COOLDOWN);
                telemetry::record(match prepared {
                    Prepared::Reused => telemetry::Event::Reused,
                    Prepared::Audited => telemetry::Event::Prepared,
                });
            }
            _ => telemetry::record(telemetry::Event::Failed),
        }
        // Cancellation drops the semaphore permit and leaves only this Agent's
        // short cooldown. No background task outlives the requesting future.
    }

    fn remember(&self, id: &AgentId, until: Instant) {
        let mut cache = self.cooldowns.lock().expect("fleet scheduling poisoned");
        if !cache.contains_key(id) && cache.len() >= MAX_CACHED_AGENTS {
            let oldest = cache
                .iter()
                .min_by_key(|(_, expiry)| *expiry)
                .map(|(id, _)| id.clone())
                .expect("nonempty bounded cache");
            cache.remove(&oldest);
        }
        cache.insert(id.clone(), until);
    }
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(in crate::store) fn with_legacy_log_validation(mut self) -> Self {
        self.test_log_mode = TestLogMode::Legacy;
        self
    }

    /// Call before opening an append transaction or taking a local writer lock.
    /// Any failure leaves the ordinary append/proof path responsible for the
    /// outcome; quarantine is never bypassed and other Agents remain usable.
    pub(in crate::store) async fn prepare_agent_log(&self, id: &AgentId) {
        #[cfg(test)]
        if self.test_log_mode != TestLogMode::Lazy {
            return;
        }
        self.agent_log_preparation
            .prepare(id, async {
                let mut session = self
                    .client
                    .start_session()
                    .snapshot(true)
                    .await
                    .map_err(|_| ())?;
                let (agent, trusted) = read::read_proven_agent(self, id, &mut session)
                    .await
                    .map_err(|_| ())?
                    .ok_or(())?;
                if agent.status == layer2_core::sandbox::AgentStatus::Deleted {
                    return Err(());
                }
                if trusted {
                    return Ok(Prepared::Reused);
                }
                drop(session);
                preparation::prepare(self, id).await.map_err(|_| ())?;
                Ok(Prepared::Audited)
            })
            .await;
    }
}
