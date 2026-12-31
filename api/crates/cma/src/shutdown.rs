//! Cooperative shutdown and bounded background-worker drain.

use std::time::Duration;

use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{timeout_at, Instant},
};

const WORKER_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct ShutdownCoordinator {
    signal: watch::Sender<bool>,
    workers: Vec<(&'static str, JoinHandle<()>)>,
    drain_timeout: Duration,
    lifecycles: Vec<crate::agent_lifecycle::LifecycleDrain>,
}

impl ShutdownCoordinator {
    pub(crate) fn new() -> Self {
        let (signal, _) = watch::channel(false);
        Self {
            signal,
            workers: Vec::new(),
            drain_timeout: WORKER_DRAIN_TIMEOUT,
            lifecycles: Vec::new(),
        }
    }

    #[cfg(test)]
    fn with_drain_timeout(drain_timeout: Duration) -> Self {
        let mut coordinator = Self::new();
        coordinator.drain_timeout = drain_timeout;
        coordinator
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<bool> {
        self.signal.subscribe()
    }

    pub(crate) fn push(&mut self, name: &'static str, worker: JoinHandle<()>) {
        self.workers.push((name, worker));
    }

    pub(crate) fn register_lifecycle(&mut self, lifecycle: crate::agent_lifecycle::LifecycleDrain) {
        self.lifecycles.push(lifecycle);
    }

    pub(crate) async fn drain_lifecycles(
        &self,
        limit: Duration,
    ) -> Result<(), crate::agent_lifecycle::LifecycleDrainTimeout> {
        let deadline = Instant::now() + limit;
        for lifecycle in &self.lifecycles {
            lifecycle.close();
        }
        for lifecycle in &self.lifecycles {
            lifecycle
                .drain(deadline.saturating_duration_since(Instant::now()))
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn drain_agent_manager(
        &self,
        manager: Option<&crate::agent_manager::AgentManager>,
    ) -> Result<(), String> {
        let Some(manager) = manager else {
            return Ok(());
        };
        manager.stop_admission();
        let draining = async {
            self.drain_lifecycles(Duration::from_secs(5))
                .await
                .map_err(|error| error.to_string())?;
            manager.drain().await
        };
        match tokio::time::timeout(Duration::from_secs(23), draining).await {
            Ok(Ok(())) => Ok(()),
            result => {
                manager.coordinator.fail().await;
                Err(match result {
                    Ok(Err(reason)) => reason,
                    _ => "Agent Manager shutdown did not confirm drain before its deadline".into(),
                })
            }
        }
    }

    pub(crate) fn signal(&self) {
        for lifecycle in &self.lifecycles {
            lifecycle.close();
        }
        let _ = self.signal.send(true);
    }

    pub(crate) async fn drain(self) -> usize {
        self.signal();
        let deadline = Instant::now() + self.drain_timeout;
        let mut incomplete = usize::from(self.drain_lifecycles(self.drain_timeout).await.is_err());
        let mut workers = self.workers.into_iter();
        let mut overdue = Vec::new();
        while let Some((name, mut worker)) = workers.next() {
            match timeout_at(deadline, &mut worker).await {
                Ok(result) => {
                    incomplete += usize::from(result.is_err());
                    report(name, result);
                }
                Err(_) => {
                    overdue.push((name, worker));
                    overdue.extend(workers);
                    break;
                }
            }
        }

        incomplete += overdue.len();
        for (_, worker) in &overdue {
            worker.abort();
        }
        for (name, worker) in overdue {
            report(name, worker.await);
        }
        // Joined workers have released their read guards, including cancellation
        // at the drain deadline. Export those final totals before returning.
        crate::read_telemetry::emit();
        incomplete
    }
}

pub(crate) use cma_auth::shutdown::signalled;

fn report(worker: &'static str, result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        if error.is_cancelled() {
            tracing::warn!(worker, "background worker cancellation joined");
        } else {
            tracing::error!(worker, error = %error, "background worker terminated unexpectedly");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cooperative_worker_is_signalled_and_joined() {
        let mut coordinator = ShutdownCoordinator::new();
        let signal = coordinator.subscribe();
        coordinator.push("fixture", tokio::spawn(signalled(signal)));

        assert_eq!(coordinator.drain().await, 0);
    }

    #[tokio::test]
    async fn panicked_worker_counts_as_incomplete() {
        let mut coordinator = ShutdownCoordinator::new();
        coordinator.push(
            "fixture",
            tokio::spawn(async { panic!("fixture worker panic") }),
        );

        assert_eq!(coordinator.drain().await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn uncooperative_worker_is_aborted_after_the_total_deadline() {
        let mut coordinator = ShutdownCoordinator::with_drain_timeout(Duration::from_secs(1));
        coordinator.push("fixture", tokio::spawn(std::future::pending()));
        let draining = tokio::spawn(coordinator.drain());
        tokio::task::yield_now().await;

        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(draining.await.unwrap(), 1);
    }
}

mod platform_signals;
pub(crate) use platform_signals::shutdown_signal;

#[path = "shutdown/contained.rs"]
mod contained;
pub(crate) const CONTAINED_PROCESS_LIMIT: Duration = contained::PROCESS_LIMIT;
pub(crate) const CONTAINED_HTTP_LIMIT: Duration = contained::HTTP_LIMIT;
